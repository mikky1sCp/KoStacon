//! Dependency-free QR Code (Model 2, byte mode, error-correction level M).
//!
//! The encoder is a Rust port of the MIT-licensed "QRCode for JavaScript" by
//! Kazuhiko Arase (the copy vendored in `qrcode-terminal` 0.12.0). It is used
//! locally for receive screens; no data leaves the machine and no external QR
//! service is called. Byte mode always encodes UTF-8, so Russian labels and
//! messages are preserved.
//!
//! The reference crate `qrcode` was unavailable in the fully offline build
//! environment; this implementation is covered by reference-matrix hashes
//! generated with the original encoder (see unit tests).

use crate::qr_tables::{PATTERN_POSITIONS, RS_BLOCKS_M};
use sha2::{Digest, Sha256};
use std::fmt;

const G15: u32 = (1 << 10) | (1 << 8) | (1 << 5) | (1 << 4) | (1 << 2) | (1 << 1) | 1;
const G18: u32 = (1 << 12) | (1 << 11) | (1 << 10) | (1 << 9) | (1 << 8) | (1 << 5) | (1 << 2) | 1;
const G15_MASK: u32 = (1 << 14) | (1 << 12) | (1 << 10) | (1 << 4) | (1 << 1);
const MODE_BYTE: u32 = 0b0100;
/// Error-correction level M indicator in QR format information.
const EC_LEVEL_M: u32 = 0b00;
const PAD0: u8 = 0xEC;
const PAD1: u8 = 0x11;
const QUIET_ZONE: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QrError {
    DataEmpty,
    DataTooLong(usize),
}

impl fmt::Display for QrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DataEmpty => f.write_str("QR payload must not be empty"),
            Self::DataTooLong(bytes) => write!(
                f,
                "QR payload is too long ({bytes} UTF-8 bytes); maximum for level M is 2331 bytes"
            ),
        }
    }
}

impl std::error::Error for QrError {}

/// A square QR matrix including the mandatory 4-module quiet zone? No: the
/// stored matrix contains only data/function modules; renderers add the quiet
/// zone themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrCode {
    version: u8,
    size: usize,
    modules: Vec<Vec<bool>>,
}

impl QrCode {
    /// Encode `data` as UTF-8 bytes, choosing the smallest version 1..=40.
    pub fn encode(data: &str) -> Result<Self, QrError> {
        let bytes = data.as_bytes();
        if bytes.is_empty() {
            return Err(QrError::DataEmpty);
        }
        if bytes.len() > 2331 {
            return Err(QrError::DataTooLong(bytes.len()));
        }
        let version = (1..=40)
            .find(|v| {
                let bits = 4 + length_bits(MODE_BYTE, *v) + bytes.len() * 8;
                bits <= total_data_codewords(*v) * 8
            })
            .ok_or(QrError::DataTooLong(bytes.len()))?;
        let codewords = create_data(bytes, version);
        let best_mask = (0..8)
            .min_by(|a, b| {
                let la = Matrix::new(version, *a as u8, true, &codewords).lost_point();
                let lb = Matrix::new(version, *b as u8, true, &codewords).lost_point();
                la.total_cmp(&lb)
            })
            .unwrap_or(0);
        let built = Matrix::new(version, best_mask as u8, false, &codewords);
        let size = built.count;
        let mut modules = Vec::with_capacity(size);
        for row in built.modules {
            modules.push(row.into_iter().map(|m| m.unwrap_or(false)).collect());
        }
        Ok(Self {
            version: version as u8,
            size,
            modules,
        })
    }

    pub fn version(&self) -> u8 {
        self.version
    }

    /// Number of modules per side (21 for version 1, 177 for version 40).
    pub fn size(&self) -> usize {
        self.size
    }

    pub fn modules(&self) -> &[Vec<bool>] {
        &self.modules
    }

    pub fn is_dark(&self, row: usize, col: usize) -> bool {
        self.modules
            .get(row)
            .and_then(|r| r.get(col))
            .copied()
            .unwrap_or(false)
    }

    /// Row-major `0`/`1` representation, useful for stable test hashes.
    pub fn to_bits(&self) -> String {
        let mut out = String::with_capacity(self.size * self.size);
        for row in &self.modules {
            for dark in row {
                out.push(if *dark { '1' } else { '0' });
            }
        }
        out
    }

    pub fn bits_sha256_hex(&self) -> String {
        hex_encode(&Sha256::digest(self.to_bits().as_bytes()))
    }

    /// Plain-text rendering with two characters per module and a 4-module
    /// quiet zone. Dark modules are `##`, light modules two spaces.
    pub fn render_ascii(&self) -> String {
        let full = self.size + 2 * QUIET_ZONE;
        let mut out = String::new();
        for r in 0..full {
            for c in 0..full {
                let dark = self.dark_with_quiet(r, c);
                out.push_str(if dark { "##" } else { "  " });
            }
            out.push('\n');
        }
        out
    }

    /// ANSI half-block rendering: one text row carries two module rows, black
    /// modules use the foreground and light modules the background, so the
    /// code remains scannable on both dark and light terminal themes.
    pub fn render_ansi_half_blocks(&self) -> String {
        let full = self.size + 2 * QUIET_ZONE;
        let rows = full.div_ceil(2);
        let mut out = String::with_capacity(rows * (full + 16));
        for pair in 0..rows {
            out.push_str("\x1b[30;47m");
            let top = pair * 2;
            let bottom = top + 1;
            for c in 0..full {
                let top_dark = self.dark_with_quiet(top, c);
                let bottom_dark = bottom < full && self.dark_with_quiet(bottom, c);
                out.push(match (top_dark, bottom_dark) {
                    (false, false) => ' ',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (true, true) => '█',
                });
            }
            out.push_str("\x1b[0m\n");
        }
        out
    }

    fn dark_with_quiet(&self, row: usize, col: usize) -> bool {
        if row < QUIET_ZONE || col < QUIET_ZONE {
            return false;
        }
        let r = row - QUIET_ZONE;
        let c = col - QUIET_ZONE;
        r < self.size && c < self.size && self.modules[r][c]
    }
}

/// Render an ANSI half-block QR for `data`.
pub fn render_ansi_half_blocks(data: &str) -> Result<String, QrError> {
    Ok(QrCode::encode(data)?.render_ansi_half_blocks())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

// ----------------------------------------------------------------------
// GF(256) with primitive polynomial x^8 + x^4 + x^3 + x^2 + 1 (0x11D)
// ----------------------------------------------------------------------

fn gf_tables() -> ([u8; 256], [u8; 256]) {
    let mut exp = [0u8; 256];
    let mut log = [0u8; 256];
    for (i, value) in exp.iter_mut().enumerate().take(8) {
        *value = 1u8 << i;
    }
    for i in 8..256 {
        exp[i] = exp[i - 4] ^ exp[i - 5] ^ exp[i - 6] ^ exp[i - 8];
    }
    for i in 0..255 {
        log[exp[i] as usize] = i as u8;
    }
    (exp, log)
}

fn gexp(exp: &[u8; 256], n: i32) -> u8 {
    let n = n.rem_euclid(255);
    exp[n as usize]
}

fn glog(log: &[u8; 256], n: u8) -> i32 {
    // Multiplication never calls glog(0); keep a defensive branch.
    if n == 0 {
        0
    } else {
        log[n as usize] as i32
    }
}

/// Reed-Solomon generator polynomial `(x - a^0)...(x - a^(ec-1))`, with the
/// leading coefficient first.
fn rs_generator(exp: &[u8; 256], log: &[u8; 256], ec_len: usize) -> Vec<u8> {
    let mut poly = vec![1u8];
    for i in 0..ec_len {
        let mut next = vec![0u8; poly.len() + 1];
        let root = gexp(exp, i as i32);
        for (j, coeff) in poly.iter().enumerate() {
            next[j] ^= *coeff;
            if *coeff != 0 {
                next[j + 1] ^= gexp(exp, glog(log, *coeff) + glog(log, root));
            }
        }
        poly = next;
    }
    poly
}

/// Remainder of `data(x) * x^ec_len` divided by the RS generator polynomial.
fn rs_remainder(exp: &[u8; 256], log: &[u8; 256], data: &[u8], ec_len: usize) -> Vec<u8> {
    let generator = rs_generator(exp, log, ec_len);
    let mut rem = vec![0u8; ec_len];
    if ec_len == 0 {
        return rem;
    }
    for &byte in data {
        let factor = byte ^ rem[0];
        for i in 0..ec_len - 1 {
            rem[i] = rem[i + 1];
        }
        rem[ec_len - 1] = 0;
        if factor != 0 {
            for (i, gen_coeff) in generator.iter().skip(1).enumerate() {
                rem[i] ^= gexp(exp, glog(log, factor) + glog(log, *gen_coeff));
            }
        }
    }
    rem
}

// ----------------------------------------------------------------------
// Blocks, bit buffer and codeword creation
// ----------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct RsBlock {
    total: usize,
    data: usize,
}

fn rs_blocks(version: usize) -> Vec<RsBlock> {
    let groups = RS_BLOCKS_M[version - 1];
    let mut out = Vec::new();
    for chunk in groups.chunks(3) {
        let count = chunk[0];
        let total = chunk[1];
        let data = chunk[2];
        for _ in 0..count {
            out.push(RsBlock { total, data });
        }
    }
    out
}

fn total_data_codewords(version: usize) -> usize {
    rs_blocks(version).iter().map(|b| b.data).sum()
}

fn length_bits(mode: u32, version: usize) -> usize {
    debug_assert_eq!(mode, MODE_BYTE);
    if version <= 9 {
        8
    } else {
        // 10..=26 and 27..=40 both use 16 bits for byte mode.
        16
    }
}

#[derive(Default)]
struct BitBuffer {
    bytes: Vec<u8>,
    len_bits: usize,
}

impl BitBuffer {
    fn put(&mut self, value: u32, length: usize) {
        for i in 0..length {
            let bit = (value >> (length - i - 1)) & 1 == 1;
            self.put_bit(bit);
        }
    }

    fn put_bit(&mut self, bit: bool) {
        let index = self.len_bits / 8;
        if self.bytes.len() <= index {
            self.bytes.push(0);
        }
        if bit {
            self.bytes[index] |= 0x80 >> (self.len_bits % 8);
        }
        self.len_bits += 1;
    }
}

fn create_data(bytes: &[u8], version: usize) -> Vec<u8> {
    let blocks = rs_blocks(version);
    let total_data: usize = blocks.iter().map(|b| b.data).sum();
    let total_bits = total_data * 8;

    let mut buffer = BitBuffer::default();
    buffer.put(MODE_BYTE, 4);
    buffer.put(bytes.len() as u32, length_bits(MODE_BYTE, version));
    for b in bytes {
        buffer.put(*b as u32, 8);
    }
    debug_assert!(buffer.len_bits <= total_bits);
    if buffer.len_bits + 4 <= total_bits {
        buffer.put(0, 4);
    }
    while buffer.len_bits % 8 != 0 {
        buffer.put_bit(false);
    }
    let mut pad = false;
    while buffer.len_bits < total_bits {
        buffer.put(if pad { PAD1 } else { PAD0 } as u32, 8);
        pad = !pad;
    }
    debug_assert_eq!(buffer.bytes.len(), total_data);

    let (exp, log) = gf_tables();
    let mut data_blocks: Vec<Vec<u8>> = Vec::with_capacity(blocks.len());
    let mut ec_blocks: Vec<Vec<u8>> = Vec::with_capacity(blocks.len());
    let mut offset = 0;
    for block in &blocks {
        let data = buffer.bytes[offset..offset + block.data].to_vec();
        offset += block.data;
        let ec_len = block.total - block.data;
        let ec = rs_remainder(&exp, &log, &data, ec_len);
        data_blocks.push(data);
        ec_blocks.push(ec);
    }
    debug_assert_eq!(offset, total_data);

    let max_data = data_blocks.iter().map(Vec::len).max().unwrap_or(0);
    let max_ec = ec_blocks.iter().map(Vec::len).max().unwrap_or(0);
    let total_codewords: usize = blocks.iter().map(|b| b.total).sum();
    let mut out = Vec::with_capacity(total_codewords);
    for i in 0..max_data {
        for block in &data_blocks {
            if i < block.len() {
                out.push(block[i]);
            }
        }
    }
    for i in 0..max_ec {
        for block in &ec_blocks {
            if i < block.len() {
                out.push(block[i]);
            }
        }
    }
    debug_assert_eq!(out.len(), total_codewords);
    out
}

// ----------------------------------------------------------------------
// Matrix construction
// ----------------------------------------------------------------------

fn get_bch_digit(data: u32) -> u32 {
    let mut digit = 0;
    let mut value = data;
    while value != 0 {
        digit += 1;
        value >>= 1;
    }
    digit
}

fn bch_type_info(data: u32) -> u32 {
    let mut d = data << 10;
    while get_bch_digit(d) >= get_bch_digit(G15) {
        d ^= G15 << (get_bch_digit(d) - get_bch_digit(G15));
    }
    ((data << 10) | d) ^ G15_MASK
}

fn bch_type_number(data: u32) -> u32 {
    let mut d = data << 12;
    while get_bch_digit(d) >= get_bch_digit(G18) {
        d ^= G18 << (get_bch_digit(d) - get_bch_digit(G18));
    }
    (data << 12) | d
}

fn mask_bit(mask: u8, row: usize, col: usize) -> bool {
    let i = row as i64;
    let j = col as i64;
    match mask {
        0 => (i + j) % 2 == 0,
        1 => i % 2 == 0,
        2 => j % 3 == 0,
        3 => (i + j) % 3 == 0,
        4 => ((i / 2) + (j / 3)) % 2 == 0,
        5 => (i * j) % 2 + (i * j) % 3 == 0,
        6 => ((i * j) % 2 + (i * j) % 3) % 2 == 0,
        7 => ((i + j) % 2 + (i * j) % 3) % 2 == 0,
        _ => unreachable!("mask pattern is masked with 0..=7"),
    }
}

struct Matrix {
    version: usize,
    ec_level: u32,
    count: usize,
    modules: Vec<Vec<Option<bool>>>,
}

impl Matrix {
    fn new(version: usize, mask: u8, test: bool, codewords: &[u8]) -> Self {
        let count = version * 4 + 17;
        let mut this = Self {
            version,
            ec_level: EC_LEVEL_M,
            count,
            modules: vec![vec![None; count]; count],
        };
        this.setup_position_probe_pattern(0, 0);
        this.setup_position_probe_pattern(count - 7, 0);
        this.setup_position_probe_pattern(0, count - 7);
        this.setup_position_adjust_pattern();
        this.setup_timing_pattern();
        this.setup_type_info(test, mask);
        if version >= 7 {
            this.setup_type_number(test);
        }
        this.map_data(codewords, mask);
        this
    }

    fn setup_position_probe_pattern(&mut self, row: usize, col: usize) {
        let row = row as isize;
        let col = col as isize;
        for r in -1..=7isize {
            let rr = row + r;
            if rr < 0 || rr as usize >= self.count {
                continue;
            }
            for c in -1..=7isize {
                let cc = col + c;
                if cc < 0 || cc as usize >= self.count {
                    continue;
                }
                let dark = (0..=6).contains(&r)
                    && (0..=6).contains(&c)
                    && ((r == 0 || r == 6 || c == 0 || c == 6)
                        || ((2..=4).contains(&r) && (2..=4).contains(&c)));
                self.modules[rr as usize][cc as usize] = Some(dark);
            }
        }
    }

    fn setup_timing_pattern(&mut self) {
        for r in 8..self.count - 8 {
            if self.modules[r][6].is_none() {
                self.modules[r][6] = Some(r % 2 == 0);
            }
        }
        for c in 8..self.count - 8 {
            if self.modules[6][c].is_none() {
                self.modules[6][c] = Some(c % 2 == 0);
            }
        }
    }

    fn setup_position_adjust_pattern(&mut self) {
        let positions = PATTERN_POSITIONS[self.version - 1];
        for &row in positions {
            for &col in positions {
                if self.modules[row][col].is_some() {
                    continue;
                }
                for r in -2..=2isize {
                    for c in -2..=2isize {
                        // The centre was checked to be empty, so for versions
                        // with alignment/pooter overlap the table value is None.
                        let dark = r.abs() == 2 || c.abs() == 2 || (r == 0 && c == 0);
                        let rr = (row as isize + r) as usize;
                        let cc = (col as isize + c) as usize;
                        self.modules[rr][cc] = Some(dark);
                    }
                }
            }
        }
    }

    fn setup_type_number(&mut self, test: bool) {
        let bits = bch_type_number(self.version as u32);
        for i in 0..18 {
            let dark = !test && ((bits >> i) & 1) == 1;
            self.modules[i / 3][i % 3 + self.count - 8 - 3] = Some(dark);
        }
        for i in 0..18 {
            let dark = !test && ((bits >> i) & 1) == 1;
            self.modules[i % 3 + self.count - 8 - 3][i / 3] = Some(dark);
        }
    }

    fn setup_type_info(&mut self, test: bool, mask: u8) {
        let data = (self.ec_level << 3) | mask as u32;
        let bits = bch_type_info(data);
        for v in 0..15 {
            let dark = !test && ((bits >> v) & 1) == 1;
            if v < 6 {
                self.modules[v][8] = Some(dark);
            } else if v < 8 {
                self.modules[v + 1][8] = Some(dark);
            } else {
                self.modules[self.count - 15 + v][8] = Some(dark);
            }
        }
        for h in 0..15 {
            let dark = !test && ((bits >> h) & 1) == 1;
            if h < 8 {
                self.modules[8][self.count - h - 1] = Some(dark);
            } else if h < 9 {
                self.modules[8][15 - h - 1 + 1] = Some(dark);
            } else {
                self.modules[8][15 - h - 1] = Some(dark);
            }
        }
        self.modules[self.count - 8][8] = Some(!test);
    }

    fn map_data(&mut self, data: &[u8], mask: u8) {
        let mut inc: isize = -1;
        let mut row: isize = self.count as isize - 1;
        let mut bit_index: i32 = 7;
        let mut byte_index = 0usize;
        let mut col = self.count as isize - 1;
        while col > 0 {
            if col == 6 {
                col -= 1;
            }
            loop {
                for c in 0..2 {
                    let cc = (col - c) as usize;
                    let rr = row as usize;
                    if self.modules[rr][cc].is_none() {
                        let mut dark = false;
                        if byte_index < data.len() {
                            dark = ((data[byte_index] >> bit_index) & 1) == 1;
                        }
                        if mask_bit(mask, rr, cc) {
                            dark = !dark;
                        }
                        self.modules[rr][cc] = Some(dark);
                        bit_index -= 1;
                        if bit_index == -1 {
                            byte_index += 1;
                            bit_index = 7;
                        }
                    }
                }
                row += inc;
                if row < 0 || row >= self.count as isize {
                    row -= inc;
                    inc = -inc;
                    break;
                }
            }
            col -= 2;
        }
    }

    fn is_dark(&self, row: usize, col: usize) -> bool {
        self.modules
            .get(row)
            .and_then(|r| r.get(col))
            .copied()
            .flatten()
            .unwrap_or(false)
    }

    /// The reference encoder's floating-point "lost point" heuristic. The
    /// level-4 term deliberately keeps its fractional value so mask selection
    /// matches the reference encoder exactly.
    fn lost_point(&self) -> f64 {
        let n = self.count;
        let mut lost: u64 = 0;
        // Level 1: 3x3 neighbourhoods with more than five same-colour modules.
        for row in 0..n {
            for col in 0..n {
                let dark = self.is_dark(row, col);
                let mut same = 0u64;
                for r in -1..=1isize {
                    for c in -1..=1isize {
                        if r == 0 && c == 0 {
                            continue;
                        }
                        let rr = row as isize + r;
                        let cc = col as isize + c;
                        if rr < 0 || cc < 0 || rr as usize >= n || cc as usize >= n {
                            continue;
                        }
                        if dark == self.is_dark(rr as usize, cc as usize) {
                            same += 1;
                        }
                    }
                }
                if same > 5 {
                    lost += 3 + same - 5;
                }
            }
        }
        // Level 2: monochrome 2x2 blocks.
        for row in 0..n.saturating_sub(1) {
            for col in 0..n.saturating_sub(1) {
                let mut count = 0;
                for (dr, dc) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    if self.is_dark(row + dr, col + dc) {
                        count += 1;
                    }
                }
                if count == 0 || count == 4 {
                    lost += 3;
                }
            }
        }
        // Level 3: 1:1:3:1:1 finder-like patterns in rows and columns.
        for row in 0..n {
            for col in 0..n.saturating_sub(6) {
                let p = [
                    self.is_dark(row, col),
                    !self.is_dark(row, col + 1),
                    self.is_dark(row, col + 2),
                    self.is_dark(row, col + 3),
                    self.is_dark(row, col + 4),
                    !self.is_dark(row, col + 5),
                    self.is_dark(row, col + 6),
                ];
                if p == [true, true, true, true, true, true, true] {
                    lost += 40;
                }
            }
        }
        for col in 0..n {
            for row in 0..n.saturating_sub(6) {
                let p = [
                    self.is_dark(row, col),
                    !self.is_dark(row + 1, col),
                    self.is_dark(row + 2, col),
                    self.is_dark(row + 3, col),
                    self.is_dark(row + 4, col),
                    !self.is_dark(row + 5, col),
                    self.is_dark(row + 6, col),
                ];
                if p == [true, true, true, true, true, true, true] {
                    lost += 40;
                }
            }
        }
        // Level 4: deviation of the dark-module ratio from 50%.
        let dark_count = (0..n)
            .flat_map(|r| (0..n).map(move |c| (r, c)))
            .filter(|(r, c)| self.is_dark(*r, *c))
            .count() as f64;
        let area = (n * n) as f64;
        let ratio_term = (100.0 * dark_count / area - 50.0).abs() / 5.0 * 10.0;
        lost as f64 + ratio_term
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_hash(input: &str) -> (u8, String) {
        let qr = QrCode::encode(input).unwrap();
        (qr.version(), qr.bits_sha256_hex())
    }

    #[test]
    fn matches_reference_qrcode_javascript_vectors() {
        // SHA-256 over row-major 0/1 matrices produced by the original
        // MIT-licensed encoder (qrcode-terminal 0.12.0 vendor/QRCode).
        let vectors: [(&str, u8, &str); 5] = [
            ("hello", 1, "338c689e0fc5d63d4141c0bc4ca13017a9e3974f725d62a44c46f7de3cb4b170"),
            (
                "kostacon:kst1qexample?amount=1&token=kst",
                3,
                "0d8003a5bf63f8862d97ce98023040673c4b098a8a90df83daff18ce53b04b0b",
            ),
            (
                "https://example.org/",
                2,
                "e0dfad36fe2bf4c3cb6516e4c939b2de0782ded813322b9f1d45899f117334f9",
            ),
            (
                "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                6,
                "4cd76af8090830473677ca4abe6ef3f43f2516dfb9f2b840708a0c23233a209a",
            ),
            (
                "Kostacon wallet receive URI 0123456789 Kostacon wallet receive URI 0123456789 Kostacon wallet receive URI 0123456789 Kostacon wallet receive URI 0123456789 ",
                9,
                "61392a98985bf50b07d0cd0c47a918e2ebf7c472d6369d618d199bb7c574f766",
            ),
        ];
        for (input, version, hash) in &vectors {
            let (got_version, got_hash) = reference_hash(input);
            assert_eq!(got_version, *version, "version for {:?}", input);
            assert_eq!(got_hash, *hash, "matrix hash for {:?}", input);
        }
        // Large payload vector: 500 x 'x' selects version 17.
        let (got_version, got_hash) = reference_hash(&"x".repeat(500));
        assert_eq!(got_version, 17);
        assert_eq!(
            got_hash,
            "7cc5587e68ec5dbc67ab6df02bd7d38d6c9a18d2cdd83fe2338e9952392638b5"
        );
    }

    #[test]
    fn matrix_dimensions_follow_version() {
        let qr = QrCode::encode("hello").unwrap();
        assert_eq!(qr.version(), 1);
        assert_eq!(qr.size(), 21);
        assert_eq!(qr.modules().len(), 21);
        assert!(qr.modules().iter().all(|row| row.len() == 21));
        // Finder pattern corners.
        for (r, c) in [(0, 0), (0, 6), (6, 0), (6, 6)] {
            assert!(qr.is_dark(r, c));
        }
        assert!(!qr.is_dark(1, 1));
        assert!(qr.is_dark(3, 3));
        assert!(!qr.is_dark(7, 7));
        assert!(!qr.is_dark(999, 999));
        assert_eq!(qr.to_bits().len(), 441);
    }

    #[test]
    fn utf8_and_long_payloads_select_larger_versions_and_fit_tables() {
        let cyrillic = QrCode::encode("kostacon:получатель?label=Привет").unwrap();
        assert!(cyrillic.version() >= 4);
        assert_eq!(cyrillic.size(), cyrillic.version() as usize * 4 + 17);
        let longest = QrCode::encode(&"a".repeat(2331)).unwrap();
        assert_eq!(longest.version(), 40);
        assert_eq!(longest.size(), 177);
        assert!(QrCode::encode(&"a".repeat(2332)).is_err());
        assert_eq!(QrCode::encode(""), Err(QrError::DataEmpty));
        assert_eq!(
            QrCode::encode(&"a".repeat(4000)),
            Err(QrError::DataTooLong(4000))
        );
    }

    #[test]
    fn ascii_and_ansi_rendering_have_expected_shape() {
        let qr = QrCode::encode("hello").unwrap();
        let ascii = qr.render_ascii();
        let lines: Vec<&str> = ascii.lines().collect();
        assert_eq!(lines.len(), 21 + 8);
        assert!(lines.iter().all(|l| l.chars().count() == (21 + 8) * 2));
        // Quiet zone starts with spaces only.
        assert!(lines[0].chars().all(|c| c == ' '));
        // The first non-quiet row starts with 4 light modules (8 spaces) and
        // then the top row of the left finder pattern.
        assert!(lines[4].starts_with("        ##"));
        let ansi = qr.render_ansi_half_blocks();
        let ansi_lines: Vec<&str> = ansi.lines().collect();
        assert_eq!(ansi_lines.len(), (21usize + 8).div_ceil(2));
        assert!(ansi
            .lines()
            .all(|l| l.starts_with("\x1b[30;47m") && l.ends_with("\x1b[0m")));
        assert!(ansi.contains('▀') || ansi.contains('▄') || ansi.contains('█'));
        assert_eq!(render_ansi_half_blocks("hello").unwrap(), ansi);
        assert!(render_ansi_half_blocks("").is_err());
    }

    #[test]
    fn rs_blocks_and_data_codewords_match_known_capacity() {
        // Version 1-M: 16 data codewords + 10 EC = 26 total.
        assert_eq!(total_data_codewords(1), 16);
        assert_eq!(rs_blocks(1)[0].total, 26);
        let data = create_data(b"hello", 1);
        assert_eq!(data.len(), 26);
        // Version 40-M: 2334 data codewords, 2331 bytes max in byte mode.
        assert_eq!(total_data_codewords(40), 2334);
    }
}
