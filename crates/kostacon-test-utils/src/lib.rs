//! Shared deterministic test infrastructure for KoStacon.
//!
//! The crate is intentionally test-only (`publish = false`) and does not add
//! any protocol functionality. It contains the five interfaces used by the
//! v0.4.0 test plan:
//!
//! * [`TestFixture`] — deterministic wallet, blocks, chain state and mature
//!   outputs;
//! * [`MockStorage`] — an in-memory [`Storage`] with injectable failures;
//! * [`MockTransport`] — an in-memory [`Transport`] for P2P tests;
//! * [`PropertyTestHarness`] — fixed-seed proptest configuration;
//! * [`FuzzCorpus`] — deterministic corpus loading and mutation.

#![forbid(unsafe_code)]

use kostacon_core::builder::build_coinbase_with_ephemeral;
use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_core::params::{
    block_subsidy, BLOCK_VERSION, GENESIS_TIMESTAMP, INITIAL_DIFFICULTY_BITS,
    TARGET_BLOCK_TIME_SECS,
};
use kostacon_core::storage::Storage;
use kostacon_core::types::{Block, BlockHeader, ChainState, Hash32, Transaction};
use kostacon_core::CoreError;
use kostacon_crypto::hash::generator_g;
use kostacon_crypto::Scalar;
use kostacon_net::protocol::{encode_frame, Message};
use kostacon_net::transport::{split_host_port, Connection, Listener, Transport};
use kostacon_wallet::Wallet;
use rand::{Rng, SeedableRng};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Deterministic account used by [`TestFixture`].
pub const TEST_SEED: [u8; 32] = [0x42; 32];
/// Number of synthetic funding blocks (heights 1..=17) created by default.
pub const DEFAULT_FUNDING_BLOCKS: u64 = 18;

/// Deterministic test fixture: wallet, synthetic blocks and derived chain state.
///
/// The embedded genesis is the real v0.3.0 genesis. Funding blocks are
/// deterministically-built coinbase blocks (fixed ephemeral scalar per height,
/// fixed timestamps) without proof-of-work; they are suitable for wallet,
/// mempool and validation tests, not for testing ancestor PoW. Blocks produced
/// through [`TestFixture::mine_next_block`] are fully mined and validated.
pub struct TestFixture {
    pub wallet: Wallet,
    pub recipient: kostacon_crypto::Address,
    pub blocks: Vec<Block>,
    pub state: ChainState,
    pub next_height: u64,
}

impl Default for TestFixture {
    fn default() -> Self {
        Self::new()
    }
}

impl TestFixture {
    /// Default fixture for the public dev founder seed (`[0x42; 32]`).
    pub fn new() -> Self {
        Self::with_seed(TEST_SEED, DEFAULT_FUNDING_BLOCKS)
    }

    /// Fixture for an arbitrary seed with `funding_blocks` synthetic coinbase
    /// blocks. At least 18 blocks are needed for a default ring of 8 at the
    /// resulting next height.
    pub fn with_seed(seed: [u8; 32], funding_blocks: u64) -> Self {
        let mut wallet = Wallet::from_seed(seed);
        // Deterministic fixtures keep the legacy ring size 8 (wallets default
        // to 16 in v0.6.0); tests that exercise 16/32 configure the ring size.
        wallet.set_ring_size(8).unwrap();
        for _ in 0..3 {
            wallet.allocate_address();
        }
        let recipient = wallet.address_at(1);

        let mut blocks = vec![genesis_block()];
        let mut state = ChainState::new();
        state.apply_block(&blocks[0]);
        for height in 1..funding_blocks {
            let tx = build_coinbase_with_ephemeral(
                height,
                &wallet.address_at(0),
                block_subsidy(height),
                &Scalar::from(height + 1),
            )
            .expect("deterministic coinbase");
            let prev_hash = state.tip_hash;
            let header = BlockHeader {
                version: BLOCK_VERSION,
                height,
                prev_hash,
                merkle_root: [0u8; 32],
                timestamp: GENESIS_TIMESTAMP + height * TARGET_BLOCK_TIME_SECS,
                difficulty_bits: INITIAL_DIFFICULTY_BITS,
                nonce: 0,
                pouw_root: [0u8; 32],
            };
            let mut header = header;
            header.merkle_root = kostacon_core::merkle::merkle_root(&[tx.txid()]);
            let block = Block::new(header, vec![tx]);
            state.apply_block(&block);
            blocks.push(block);
        }
        let next_height = funding_blocks;
        Self {
            wallet,
            recipient,
            blocks,
            state,
            next_height,
        }
    }

    /// Parent headers in ascending height order.
    pub fn parent_headers(&self) -> Vec<BlockHeader> {
        self.blocks.iter().map(|b| b.header.clone()).collect()
    }

    /// Build a valid confidential transaction from the fixture wallet.
    pub fn build_transaction(&self, amount: u64, fee: Option<u64>) -> Transaction {
        self.wallet
            .build_transaction(
                &self.blocks,
                &self.state,
                &self.recipient,
                amount,
                fee,
                self.next_height,
            )
            .expect("fixture transaction")
    }

    /// Mine a block with `transactions` plus a fresh wallet coinbase, validate
    /// it against the fixture chain, and append it to the fixture.
    pub fn mine_next_block(&mut self, transactions: Vec<Transaction>) -> Block {
        let height = self.next_height;
        let coinbase = self
            .wallet
            .build_coinbase_for_latest(height)
            .expect("fixture coinbase");
        let mut txs = Vec::with_capacity(transactions.len() + 1);
        txs.push(coinbase);
        txs.extend(transactions);
        let mut header = Block::header_with_root(
            height,
            self.state.tip_hash,
            self.blocks
                .last()
                .map(|b| b.header.timestamp)
                .unwrap_or(GENESIS_TIMESTAMP)
                + TARGET_BLOCK_TIME_SECS,
            Sha256Pow.expected_difficulty_bits(&self.parent_headers()),
            txs.clone(),
        );
        Sha256Pow.mine(&mut header).expect("fixture PoW");
        let block = Block::new(header, txs);
        kostacon_core::validation::validate_block(
            &block,
            &self.parent_headers(),
            &self.state,
            &Sha256Pow,
            None,
        )
        .expect("fixture block validates");
        self.state.apply_block(&block);
        self.blocks.push(block.clone());
        self.next_height += 1;
        block
    }

    /// Mine one empty (coinbase-only) block.
    pub fn mine_empty_block(&mut self) -> Block {
        self.mine_next_block(Vec::new())
    }

    /// Fixture blocks with the current tip as the last element.
    pub fn tip(&self) -> &Block {
        self.blocks.last().expect("fixture has a genesis block")
    }
}

/// Decode the committed genesis block without depending on the node crate
/// (which would create a dependency cycle with test-only consumers).
pub fn genesis_block() -> Block {
    serde_json::from_str(include_str!("../../../genesis.json"))
        .expect("committed genesis.json must decode")
}

/// In-memory [`Storage`] implementation with deterministic failure injection.
pub struct MockStorage {
    inner: Mutex<MockStorageInner>,
}

#[derive(Default)]
struct MockStorageInner {
    blocks: BTreeMap<Hash32, Block>,
    meta: BTreeMap<String, String>,
    tip: Option<Hash32>,
    fail_save_block: bool,
    fail_set_canonical: bool,
    fail_integrity: bool,
    fail_meta: bool,
    save_calls: u64,
    canonical_calls: u64,
}

impl Default for MockStorage {
    fn default() -> Self {
        Self::new()
    }
}

impl MockStorage {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(MockStorageInner::default()),
        }
    }

    /// Storage preloaded with blocks and the last block as active tip.
    pub fn with_blocks(blocks: &[Block]) -> Self {
        let storage = Self::new();
        {
            let mut inner = storage.lock();
            for block in blocks {
                inner.blocks.insert(block.hash(), block.clone());
            }
            inner.tip = blocks.last().map(|b| b.hash());
        }
        storage
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MockStorageInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_fail_save_block(&self, fail: bool) {
        self.lock().fail_save_block = fail;
    }

    pub fn set_fail_set_canonical(&self, fail: bool) {
        self.lock().fail_set_canonical = fail;
    }

    pub fn set_fail_integrity(&self, fail: bool) {
        self.lock().fail_integrity = fail;
    }

    pub fn set_fail_meta(&self, fail: bool) {
        self.lock().fail_meta = fail;
    }

    pub fn save_calls(&self) -> u64 {
        self.lock().save_calls
    }

    pub fn canonical_calls(&self) -> u64 {
        self.lock().canonical_calls
    }

    pub fn block_count(&self) -> usize {
        self.lock().blocks.len()
    }

    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.blocks.clear();
        inner.meta.clear();
        inner.tip = None;
    }
}

fn storage_err(msg: &str) -> CoreError {
    CoreError::Storage(msg.to_string())
}

impl Storage for MockStorage {
    fn load_all_blocks(&self) -> Result<Vec<Block>, CoreError> {
        Ok(self.lock().blocks.values().cloned().collect())
    }

    fn load_tip_hash(&self) -> Result<Option<Hash32>, CoreError> {
        Ok(self.lock().tip)
    }

    fn save_block(&self, block: &Block) -> Result<(), CoreError> {
        let mut inner = self.lock();
        inner.save_calls += 1;
        if inner.fail_save_block {
            return Err(storage_err("injected save_block failure"));
        }
        inner.blocks.insert(block.hash(), block.clone());
        Ok(())
    }

    fn set_canonical_chain(&self, blocks: &[Block]) -> Result<(), CoreError> {
        let mut inner = self.lock();
        inner.canonical_calls += 1;
        if inner.fail_set_canonical {
            return Err(storage_err("injected set_canonical_chain failure"));
        }
        if blocks.is_empty() {
            return Err(storage_err("canonical chain must not be empty"));
        }
        for block in blocks {
            inner.blocks.insert(block.hash(), block.clone());
        }
        inner.tip = Some(blocks[blocks.len() - 1].hash());
        Ok(())
    }

    fn get_meta(&self, key: &str) -> Result<Option<String>, CoreError> {
        let inner = self.lock();
        if inner.fail_meta {
            return Err(storage_err("injected get_meta failure"));
        }
        Ok(inner.meta.get(key).cloned())
    }

    fn set_meta(&self, key: &str, value: &str) -> Result<(), CoreError> {
        let mut inner = self.lock();
        if inner.fail_meta {
            return Err(storage_err("injected set_meta failure"));
        }
        inner.meta.insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn integrity_check(&self) -> Result<String, CoreError> {
        if self.lock().fail_integrity {
            return Err(storage_err("injected integrity failure"));
        }
        Ok("ok".to_string())
    }
}

/// In-memory transport for two or more [`kostacon_net::Network`] instances.
///
/// Clones share listeners and dials. Binding a configured port creates an
/// in-memory listener; dialing a bound port returns a connected pair of
/// non-blocking byte-stream mocks. No sockets, DNS or external network are
/// touched.
#[derive(Clone)]
pub struct MockTransport {
    inner: Arc<MockTransportInner>,
}

struct MockTransportInner {
    listeners: Mutex<HashMap<u16, VecDeque<Box<dyn Connection>>>>,
    next_port: AtomicU16,
    next_client_port: AtomicU16,
    dials: Mutex<Vec<String>>,
    onion: bool,
}

impl MockTransport {
    /// Transport that supports `.onion` addresses.
    pub fn new() -> Self {
        Self::with_onion(true)
    }

    pub fn with_onion(onion: bool) -> Self {
        Self {
            inner: Arc::new(MockTransportInner {
                listeners: Mutex::new(HashMap::new()),
                next_port: AtomicU16::new(20_000),
                next_client_port: AtomicU16::new(40_000),
                dials: Mutex::new(Vec::new()),
                onion,
            }),
        }
    }

    pub fn dials(&self) -> Vec<String> {
        self.inner
            .dials
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn listeners(&self) -> std::sync::MutexGuard<'_, HashMap<u16, VecDeque<Box<dyn Connection>>>> {
        self.inner
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
}

impl Default for MockTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport for MockTransport {
    fn name(&self) -> &'static str {
        "mock"
    }

    fn bind(&self, addr: &str) -> io::Result<Box<dyn Listener>> {
        // `split_host_port` intentionally rejects port 0 for peer addresses;
        // bind must accept it and allocate an ephemeral mock port.
        let (host, port) = addr
            .trim()
            .rsplit_once(':')
            .and_then(|(host, port)| port.parse::<u16>().ok().map(|port| (host, port)))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad mock bind address"))?;
        if (host != "127.0.0.1" && host != "localhost") || host.contains(':') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "MockTransport binds only loopback addresses",
            ));
        }
        let port = if port == 0 {
            self.inner.next_port.fetch_add(1, Ordering::SeqCst)
        } else {
            port
        };
        self.listeners().entry(port).or_default();
        Ok(Box::new(MockListener {
            inner: Arc::clone(&self.inner),
            port,
        }))
    }

    fn dial(&self, addr: &str, _timeout: Duration) -> io::Result<Box<dyn Connection>> {
        self.inner
            .dials
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(addr.to_string());
        let (host, port) = split_host_port(addr)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad mock peer address"))?;
        if kostacon_net::is_onion_host(&host) && !self.inner.onion {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "mock transport has onion support disabled",
            ));
        }
        let mut listeners = self.listeners();
        let queue = listeners.get_mut(&port).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::ConnectionRefused,
                format!("no mock listener on port {port}"),
            )
        })?;
        let client_port = self.inner.next_client_port.fetch_add(1, Ordering::SeqCst);
        let server_peer = format!("127.0.0.1:{port}");
        let client_peer = format!("127.0.0.1:{client_port}");
        let (client, server) = mock_pair(client_peer.clone(), server_peer);
        queue.push_back(Box::new(server));
        Ok(Box::new(client))
    }

    fn supports_onion(&self) -> bool {
        self.inner.onion
    }
}

struct MockListener {
    inner: Arc<MockTransportInner>,
    port: u16,
}

impl Listener for MockListener {
    fn local_addr_string(&self) -> io::Result<String> {
        Ok(format!("127.0.0.1:{}", self.port))
    }

    fn accept(&self) -> io::Result<Option<(Box<dyn Connection>, String)>> {
        let mut listeners = self
            .inner
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(conn) = listeners.get_mut(&self.port).and_then(|q| q.pop_front()) else {
            return Ok(None);
        };
        let peer = conn.peer_addr_string()?;
        Ok(Some((conn, peer)))
    }
}

type ByteQueue = Arc<Mutex<VecDeque<u8>>>;

struct MockConnection {
    incoming: ByteQueue,
    outgoing: ByteQueue,
    peer: String,
}

fn mock_pair(client_peer: String, server_peer: String) -> (MockConnection, MockConnection) {
    let client_to_server: ByteQueue = Arc::new(Mutex::new(VecDeque::new()));
    let server_to_client: ByteQueue = Arc::new(Mutex::new(VecDeque::new()));
    let client = MockConnection {
        incoming: Arc::clone(&server_to_client),
        outgoing: Arc::clone(&client_to_server),
        peer: server_peer,
    };
    let server = MockConnection {
        incoming: client_to_server,
        outgoing: server_to_client,
        peer: client_peer,
    };
    (client, server)
}

impl Read for MockConnection {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut queue = self.incoming.lock().unwrap_or_else(|e| e.into_inner());
        if queue.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "mock stream empty",
            ));
        }
        let n = buf.len().min(queue.len());
        for slot in &mut buf[..n] {
            *slot = queue.pop_front().expect("queue length checked");
        }
        Ok(n)
    }
}

impl Write for MockConnection {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.outgoing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(buf.iter().copied());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Connection for MockConnection {
    fn try_clone_conn(&self) -> io::Result<Box<dyn Connection>> {
        Ok(Box::new(MockConnection {
            incoming: Arc::clone(&self.incoming),
            outgoing: Arc::clone(&self.outgoing),
            peer: self.peer.clone(),
        }))
    }

    fn set_nonblocking(&self, _nonblocking: bool) -> io::Result<()> {
        Ok(())
    }

    fn set_nodelay(&self, _nodelay: bool) -> io::Result<()> {
        Ok(())
    }

    fn peer_addr_string(&self) -> io::Result<String> {
        Ok(self.peer.clone())
    }
}

/// Fixed-seed proptest runner.
#[derive(Clone, Debug)]
pub struct PropertyTestHarness {
    pub cases: u32,
    pub seed: [u8; 32],
}

impl PropertyTestHarness {
    /// Harness with a fixed ChaCha seed and no persisted failure file.
    pub fn new(cases: u32) -> Self {
        Self {
            cases,
            seed: [0x5A; 32],
        }
    }

    pub fn with_seed(cases: u32, seed: [u8; 32]) -> Self {
        Self { cases, seed }
    }

    pub fn config(&self) -> proptest::test_runner::Config {
        let mut config = proptest::test_runner::Config {
            cases: self.cases,
            failure_persistence: None,
            ..proptest::test_runner::Config::default()
        };
        config.rng_algorithm = proptest::test_runner::RngAlgorithm::ChaCha;
        let mut seed_bytes = [0u8; 8];
        seed_bytes.copy_from_slice(&self.seed[..8]);
        config.rng_seed = proptest::test_runner::RngSeed::Fixed(u64::from_le_bytes(seed_bytes));
        config
    }

    /// Run one property. The caller decides whether the strategy is meaningful;
    /// this wrapper only fixes seed, case count and failure persistence.
    pub fn run<S, F>(
        &self,
        strategy: S,
        property: F,
    ) -> Result<(), proptest::test_runner::TestError<S::Value>>
    where
        S: proptest::strategy::Strategy,
        F: Fn(S::Value) -> Result<(), proptest::test_runner::TestCaseError>,
    {
        let mut runner = proptest::test_runner::TestRunner::new(self.config());
        runner.run(&strategy, property)
    }
}

/// One corpus entry (relative name and raw bytes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzSeed {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Deterministic fuzz corpus loader and mutator.
#[derive(Clone, Debug, Default)]
pub struct FuzzCorpus {
    seeds: Vec<FuzzSeed>,
}

impl FuzzCorpus {
    /// Load every regular file below `dir`, sorted by relative path.
    pub fn from_dir(dir: impl AsRef<Path>) -> io::Result<Self> {
        let root = dir.as_ref().to_path_buf();
        let mut files = Vec::new();
        collect_files(&root, &root, &mut files)?;
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let mut seeds = Vec::with_capacity(files.len());
        for (name, path) in files {
            seeds.push(FuzzSeed {
                name,
                bytes: std::fs::read(path)?,
            });
        }
        Ok(Self { seeds })
    }

    /// Repository corpus at `fuzz/corpus`.
    pub fn bundled() -> io::Result<Self> {
        Self::from_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus"))
    }

    /// Deterministic synthetic corpus of `count` inputs. It contains real P2P
    /// frames plus pseudo-random payloads, so a smoke run always has enough
    /// inputs even when the checked-in corpus is intentionally small.
    pub fn synthetic(count: usize) -> Self {
        let mut seeds = Vec::with_capacity(count);
        for i in 0..count {
            let bytes = if i % 3 == 0 {
                encode_frame(&Message::Ping { nonce: i as u64 })
                    .expect("frame encoding cannot fail for Ping")
            } else {
                let mut rng = rand::rngs::StdRng::seed_from_u64(0xC0FF_EE00 + i as u64);
                let len = rng.gen_range(0..257);
                let mut bytes = vec![0u8; len];
                rng.fill(&mut bytes[..]);
                bytes
            };
            seeds.push(FuzzSeed {
                name: format!("synthetic/{i:05}.bin"),
                bytes,
            });
        }
        Self { seeds }
    }

    pub fn len(&self) -> usize {
        self.seeds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seeds.is_empty()
    }

    pub fn seeds(&self) -> &[FuzzSeed] {
        &self.seeds
    }

    pub fn push(&mut self, seed: FuzzSeed) {
        self.seeds.push(seed);
    }

    /// Apply deterministic mutations to a seed: truncation, byte flip,
    /// insertion, or a length-prefix change. The result is stable for the same
    /// `(index, mutation_seed)`.
    pub fn mutate(&self, index: usize, mutation_seed: u64) -> Vec<u8> {
        let Some(seed) = self.seeds.get(index) else {
            return Vec::new();
        };
        let mut rng = rand::rngs::StdRng::seed_from_u64(mutation_seed);
        let mut bytes = seed.bytes.clone();
        match mutation_seed % 5 {
            0 if !bytes.is_empty() => {
                let cut = rng.gen_range(0..=bytes.len());
                bytes.truncate(cut);
            }
            1 if !bytes.is_empty() => {
                let pos = rng.gen_range(0..bytes.len());
                bytes[pos] ^= 1u8 << rng.gen_range(0..8);
            }
            2 => {
                let pos = rng.gen_range(0..=bytes.len());
                let value = rng.gen::<u8>();
                bytes.insert(pos, value);
            }
            3 if bytes.len() >= 4 => {
                let len = (rng.gen::<u32>() % 0x10000).to_be_bytes();
                bytes[..4].copy_from_slice(&len);
            }
            _ => {
                let n = rng.gen_range(1..=8);
                for _ in 0..n {
                    bytes.push(rng.gen::<u8>());
                }
            }
        }
        bytes
    }

    /// Replay every original seed and one deterministic mutation per seed.
    pub fn replay<F: FnMut(&str, &[u8])>(&self, mut f: F) {
        for (i, seed) in self.seeds.iter().enumerate() {
            f(&seed.name, &seed.bytes);
            let mutated = self.mutate(i, 0xA5A5_0000 + i as u64);
            f(&format!("{}#mut", seed.name), &mutated);
        }
    }
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    if !dir.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("corpus directory {} does not exist", dir.display()),
        ));
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
    Ok(())
}

#[allow(dead_code)]
fn _type_checks() {
    let _ = generator_g();
    let _: Option<&dyn Fn()> = None;
}
