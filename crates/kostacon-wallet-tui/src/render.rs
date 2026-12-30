//! A tiny cell-aware ANSI renderer used by the terminal UI.
//!
//! This is deliberately *not* a full TUI framework: screens are assembled from
//! styled [`Line`]s and the occasional pre-rendered [`Row::Raw`] line (used for
//! the QR code, whose ANSI SGR codes must pass through untouched). The renderer
//! truncates and pads every styled line to the requested display width, so a
//! frame never wraps unexpectedly. Colour is optional: with `colors == false`
//! no escape sequence is emitted at all.
#![forbid(unsafe_code)]

use std::fmt::Write as _;

/// A 24-bit ANSI colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Rgb(u8, u8, u8),
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::Rgb(r, g, b)
    }
}

/// Text attributes for one span. The default style is plain terminal text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: bool,
    pub dim: bool,
    pub underline: bool,
    pub reverse: bool,
}

impl Style {
    pub const fn new() -> Self {
        Self {
            fg: None,
            bg: None,
            bold: false,
            dim: false,
            underline: false,
            reverse: false,
        }
    }

    pub const fn fg(mut self, color: Color) -> Self {
        self.fg = Some(color);
        self
    }

    pub const fn bg(mut self, color: Color) -> Self {
        self.bg = Some(color);
        self
    }

    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub const fn dim(mut self) -> Self {
        self.dim = true;
        self
    }

    pub const fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    pub const fn reverse(mut self) -> Self {
        self.reverse = true;
        self
    }

    pub fn is_plain(&self) -> bool {
        *self == Self::new()
    }

    /// Append the SGR sequence selecting this style.
    pub fn write_prefix(&self, out: &mut String) {
        if self.is_plain() {
            return;
        }
        out.push_str("\x1b[");
        let mut first = true;
        let mut part = |out: &mut String, code: &str| {
            if !first {
                out.push(';');
            }
            first = false;
            out.push_str(code);
        };
        if self.bold {
            part(out, "1");
        }
        if self.dim {
            part(out, "2");
        }
        if self.underline {
            part(out, "4");
        }
        if self.reverse {
            part(out, "7");
        }
        if let Some(Color::Rgb(r, g, b)) = self.fg {
            part(out, &format!("38;2;{r};{g};{b}"));
        }
        if let Some(Color::Rgb(r, g, b)) = self.bg {
            part(out, &format!("48;2;{r};{g};{b}"));
        }
        out.push('m');
    }
}

pub const RESET: &str = "\x1b[0m";

/// A run of text sharing one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

/// One logical line composed of styled spans.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    spans: Vec<Span>,
}

impl Line {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn plain(text: impl Into<String>) -> Self {
        Self::styled(text, Style::new())
    }

    pub fn styled(text: impl Into<String>, style: Style) -> Self {
        let text = text.into();
        let mut line = Self::new();
        if !text.is_empty() {
            line.spans.push(Span { text, style });
        }
        line
    }

    pub fn push(&mut self, text: impl Into<String>, style: Style) -> &mut Self {
        let text = text.into();
        if !text.is_empty() {
            self.spans.push(Span { text, style });
        }
        self
    }

    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// Display width, ignoring ANSI and counting wide characters as two cells.
    pub fn width(&self) -> usize {
        self.spans
            .iter()
            .map(|span| visible_width(&span.text))
            .sum()
    }
}

/// One row of a frame: either composable text or an already-ANSI-encoded raw
/// row (the QR code). Raw rows are written verbatim apart from right-padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Styled(Line),
    Raw(String),
}

impl Row {
    pub fn width(&self) -> usize {
        match self {
            Row::Styled(line) => line.width(),
            Row::Raw(raw) => visible_width(raw),
        }
    }
}

/// Display width of one character in terminal cells.
pub fn char_width(c: char) -> usize {
    if c == '\0' || c.is_control() {
        return 0;
    }
    let code = c as u32;
    // Combining marks and variation selectors occupy no cell.
    if (0x0300..=0x036F).contains(&code)
        || (0x1AB0..=0x1AFF).contains(&code)
        || (0x1DC0..=0x1DFF).contains(&code)
        || (0x20D0..=0x20FF).contains(&code)
        || (0xFE20..=0xFE2F).contains(&code)
        || code == 0x200D
        || (0xFE00..=0xFE0F).contains(&code)
    {
        return 0;
    }
    // East Asian wide / fullwidth ranges plus emoji blocks.
    let wide = (0x1100..=0x115F).contains(&code)
        || (0x2E80..=0xA4CF).contains(&code)
        || (0xAC00..=0xD7A3).contains(&code)
        || (0xF900..=0xFAFF).contains(&code)
        || (0xFE30..=0xFE4F).contains(&code)
        || (0xFF00..=0xFF60).contains(&code)
        || (0xFFE0..=0xFFE6).contains(&code)
        || (0x1F300..=0x1FAFF).contains(&code)
        || (0x20000..=0x3FFFD).contains(&code);
    if wide {
        2
    } else {
        1
    }
}

/// Remove ANSI CSI escape sequences from `text`.
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek() {
                Some('[') => {
                    chars.next();
                    // CSI parameters/intermediates end at the first final byte.
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if next == '\x07' {
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Display width of `text` after removing ANSI sequences.
pub fn visible_width(text: &str) -> usize {
    strip_ansi(text).chars().map(char_width).sum()
}

/// Replace control characters with spaces so external error text cannot inject
/// escape sequences into the frame.
pub fn sanitize(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Word-wrap `text` to `width` display cells. Newlines are preserved; long
/// words are split at the cell boundary, so the result never exceeds `width`.
pub fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let clean = sanitize(text);
    let mut out = Vec::new();
    for paragraph in clean.split('\n') {
        let mut current = String::new();
        let mut current_width = 0usize;
        for word in paragraph.split_whitespace() {
            let word_width = visible_width(word);
            if word_width > width {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
                let mut chunk = String::new();
                let mut chunk_width = 0usize;
                for ch in word.chars() {
                    let cw = char_width(ch);
                    if chunk_width + cw > width && !chunk.is_empty() {
                        out.push(std::mem::take(&mut chunk));
                        chunk_width = 0;
                    }
                    chunk.push(ch);
                    chunk_width += cw;
                }
                current = chunk;
                current_width = chunk_width;
                continue;
            }
            if current_width > 0 && current_width + 1 + word_width > width {
                out.push(std::mem::take(&mut current));
                current_width = 0;
            }
            if current_width > 0 {
                current.push(' ');
                current_width += 1;
            }
            current.push_str(word);
            current_width += word_width;
        }
        out.push(current);
    }
    out
}

fn render_line(line: &Line, width: usize, colors: bool) -> String {
    let mut out = String::with_capacity(width + 32);
    let mut used = 0usize;
    for span in &line.spans {
        if used >= width {
            break;
        }
        let mut chunk = String::new();
        let mut chunk_width = 0usize;
        let mut clipped = false;
        for ch in span.text.chars() {
            let w = char_width(ch);
            if used + chunk_width + w > width {
                clipped = true;
                break;
            }
            chunk.push(ch);
            chunk_width += w;
        }
        if !chunk.is_empty() {
            used += chunk_width;
            if colors && !span.style.is_plain() {
                let mut prefix = String::new();
                span.style.write_prefix(&mut prefix);
                out.push_str(&prefix);
                out.push_str(&chunk);
                out.push_str(RESET);
            } else {
                out.push_str(&chunk);
            }
        }
        if clipped {
            break;
        }
    }
    if used < width {
        out.extend(std::iter::repeat_n(' ', width - used));
    }
    out
}

fn render_raw(raw: &str, width: usize) -> String {
    let mut out = raw.to_string();
    let w = visible_width(raw);
    if w < width {
        out.extend(std::iter::repeat_n(' ', width - w));
    }
    out
}

/// Render rows into a frame of exactly `height` lines, each `width` cells wide
/// (for styled rows; raw rows are assumed to be constructed by the caller to
/// fit and are only right-padded). Lines are separated by `\n`; the terminal
/// loop converts those to CRLF when writing.
pub fn render_screen(rows: &[Row], width: usize, height: usize, colors: bool) -> String {
    let width = width.max(1);
    let height = height.max(1);
    let mut out = String::new();
    for index in 0..height {
        if index > 0 {
            out.push('\n');
        }
        match rows.get(index) {
            Some(Row::Styled(line)) => out.push_str(&render_line(line, width, colors)),
            Some(Row::Raw(raw)) => out.push_str(&render_raw(raw, width)),
            None => {
                let mut blank = String::with_capacity(width);
                let _ = write!(blank, "{}", " ".repeat(width));
                out.push_str(&blank);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> Style {
        Style::new().fg(Color::rgb(1, 2, 3)).bold()
    }

    #[test]
    fn lines_are_truncated_and_padded_to_exact_width() {
        let long = Line::plain("abcdefghij");
        let rows = vec![Row::Styled(long), Row::Styled(Line::plain("hi"))];
        let frame = render_screen(&rows, 5, 4, false);
        let lines: Vec<&str> = frame.split('\n').collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], "abcde");
        assert_eq!(lines[1], "hi   ");
        assert_eq!(lines[2], "     ");
        for line in &lines {
            assert_eq!(line.chars().count(), 5);
        }
    }

    #[test]
    fn truncation_respects_wide_characters() {
        let line = Line::plain("a中b");
        // Width 2 can hold the ASCII 'a' but not the two-cell CJK character.
        let rendered = render_screen(&[Row::Styled(line)], 2, 1, false);
        assert_eq!(rendered, "a ");
        assert_eq!(char_width('中'), 2);
    }

    #[test]
    fn colour_can_be_disabled_and_styles_are_emitted_when_enabled() {
        let line = Line::styled("hello", style());
        let plain = render_screen(&[Row::Styled(line.clone())], 10, 1, false);
        assert_eq!(plain, "hello     ");
        assert!(!plain.contains('\x1b'));
        let colored = render_screen(&[Row::Styled(line)], 10, 1, true);
        assert!(colored.contains("\x1b[1;38;2;1;2;3m"));
        assert!(colored.contains("hello"));
        assert_eq!(strip_ansi(&colored), "hello     ");
    }

    #[test]
    fn spans_can_be_truncated_in_the_middle_of_a_line() {
        let mut line = Line::new();
        line.push("ab", Style::new().bold());
        line.push("cdef", Style::new().underline());
        let rendered = render_screen(&[Row::Styled(line)], 4, 1, true);
        assert_eq!(strip_ansi(&rendered), "abcd");
        assert!(rendered.contains("ab"));
    }

    #[test]
    fn raw_rows_are_not_reencoded() {
        let raw = "\x1b[30;47m▀▄█ \x1b[0m".to_string();
        let rows = vec![Row::Raw(raw.clone())];
        let frame = render_screen(&rows, 10, 1, true);
        assert!(frame.starts_with(&raw));
        assert_eq!(visible_width(&frame), 10);
        assert!(frame.contains('▀'));
    }

    #[test]
    fn wrap_text_splits_long_words_and_preserves_short_words() {
        let wrapped = wrap_text("one two three four", 8);
        assert_eq!(wrapped, vec!["one two", "three", "four"]);
        let wrapped = wrap_text("abcdefghijkl", 5);
        assert_eq!(wrapped, vec!["abcde", "fghij", "kl"]);
        for line in wrap_text("hello world this is a test", 7) {
            assert!(visible_width(&line) <= 7);
        }
    }

    #[test]
    fn strip_ansi_removes_sgr_sequences() {
        assert_eq!(strip_ansi("\x1b[1;31mred\x1b[0m text"), "red text");
        assert_eq!(visible_width("a\x1b[38;2;1;2;3m中\x1b[0m"), 3);
    }

    #[test]
    fn sanitize_removes_control_characters() {
        assert_eq!(sanitize("a\x1b[31mb\nc"), "a [31mb c");
    }
}
