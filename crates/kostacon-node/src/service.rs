//! Node service (v0.3.0): chain tree, fork choice, finality guard, mempool,
//! wallet, mining and P2P callbacks (headers-first sync, Dandelion++ with
//! epochs, SPV proofs, optional cover traffic).
//!
//! ## Chain selection and finality
//! Every valid block is kept in memory and in storage, including side branches.
//! Cumulative work is `sum(2^difficulty_bits * cost_factor)` (cost factor 1 for
//! SHA-256 PoW, `DIM^3` for matmul PoUW). The active chain is the tip with the
//! greatest work; ties are broken by the lexicographically smaller block hash.
//! Reorganizations rebuild the derived state (`ChainState`) from genesis and
//! revalidate/re-add non-conflicting transactions to the mempool.
//!
//! **Finality-depth guard (persistent in v0.3.0):** if the best chain would
//! replace more than [`FINALITY_DEPTH`] blocks of the current active chain, the
//! node does NOT reorganize. It logs a warning, records the reason in
//! `finality_halt`, persists a [`FinalityHaltRecord`] through the storage layer
//! (SQLite table `finality_halt`), and rejects that block and every later
//! block with an explicit consensus error. The halt survives restarts: it is
//! restored in [`NodeService::open_with_wallet_password`] and stays in effect
//! until an operator clears it explicitly with
//! [`NodeService::reset_finality_halt`] (RPC `resetfinalityhalt` with
//! confirmation phrase). See `docs/MIGRATION.md` / `docs/TESTNET.md` for the
//! recovery runbook.
//!
//! ## Privacy
//! The service never decrypts transaction amounts for validation. Range proofs,
//! CLSAG ring signatures, key images and commitment balance are checked in
//! `kostacon_core::validation`. Wallet decryption happens only inside wallet
//! methods for outputs owned by the embedded wallet keys. Locally sent
//! transactions are propagated with Dandelion++ (stem then fluff).
//!
//! ## Cover traffic (`cover_traffic` feature, default off)
//! When compiled with `--features cover_traffic` and enabled at runtime, the
//! node can periodically originate a self-transfer transaction that spends the
//! wallet's own mature outputs and pays the value back to the wallet's latest
//! address (only the burned minimum fee leaves the wallet). It is a fully
//! consensus-valid transaction, relayed through the same Dandelion++ path as a
//! user payment, so an observer cannot distinguish it from real traffic. It is
//! never enabled by default, requires mature spendable outputs and refuses to
//! run when the spendable balance would drop below `COVER_TRAFFIC_RESERVE`.

use kostacon_core::builder::build_coinbase;
use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_core::encode::header_hash;
use kostacon_core::error::CoreError;
use kostacon_core::mempool::{Mempool, MempoolEntryInfo};
use kostacon_core::merkle::merkle_branch;
use kostacon_core::params::{
    block_subsidy, BLOCK_VERSION, FINALITY_DEPTH, GENESIS_TIMESTAMP, MAX_FUTURE_DRIFT_SECS, MIN_FEE,
};
use kostacon_core::storage::{FinalityHaltRecord, Storage};
use kostacon_core::types::{
    Block, BlockHeader, ChainState, Hash32, OutPoint, Transaction, TxProof,
};
use kostacon_core::validation::{validate_block, validate_genesis};
use kostacon_crypto::hash::{compress_point, generator_g, hex_encode};
use kostacon_crypto::ring::compute_key_image;
use kostacon_crypto::stealth::{recover_output_view, recover_output_with_spend};
use kostacon_crypto::Address;
use kostacon_net::network::{NodeApi, PeerInfo};
use kostacon_net::protocol::{Message, VersionMessage};
use kostacon_net::Network;
use kostacon_wallet::{
    Balance, HistoryRecord, OwnedOutput, OwnedOutputView, SubaddressView, Wallet, WatchOnlyOutput,
    WatchOnlyWallet, WALLET_PLAINTEXT_WARNING, WALLET_V2_UPGRADE_NOTE,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const AGENT: &str = concat!("kostacond/", env!("CARGO_PKG_VERSION"));
pub const SYNC_BATCH: u32 = 64;
/// Confirmation phrase required by `resetfinalityhalt` and
/// [`NodeService::reset_finality_halt`]. Operators must type it explicitly
/// after investigating the halt (see `docs/TESTNET.md`).
pub const FINALITY_HALT_RESET_PHRASE: &str = "RESET_FINALITY_HALT";
/// Confirmation phrase required by `getseed` when the wallet is stored in
/// plaintext (development mode, no service password to verify).
pub const GETSEED_PLAINTEXT_CONFIRM: &str = "SHOW_SEED";
/// Minimum spendable balance (atomic) that must remain after a cover-traffic
/// self-transfer; when compiled with `cover_traffic` the emitter skips its
/// tick instead of draining the wallet.
pub const COVER_TRAFFIC_RESERVE: u64 = 10 * MIN_FEE;
/// Default value moved by one cover-traffic self-transfer (1 KST). The value
/// returns to the wallet (minus the burned minimum fee); it is deliberately a
/// modest payment rather than the whole balance, and is configurable per node
/// via `set_cover_traffic_amount` / `--cover-traffic-amount-atomic`.
/// Spending the whole mature balance would consume every candidate that could
/// serve as a ring decoy (the real inputs are excluded from decoy selection),
/// so a cover transaction with `amount = available - reserve - fee` cannot be
/// built on a young chain. The default 1 KST payment leaves the rest of the
/// wallet as decoys and looks like an ordinary payment.
pub const COVER_TRAFFIC_AMOUNT: u64 = 100_000_000;
/// Maximum number of header hashes requested per `Headers` batch when the batch
/// does not extend our active tip.
const MAX_SIDE_BRANCH_FETCH: usize = 64;
const MAX_HEADER_BATCH: usize = 512;

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Select the consensus engine for the requested name (`"pow"` or `"pouw"`).
///
/// * `requested = None` or `Some("pow")`: SHA-256 PoW when the binary was built
///   with the `pow` feature; otherwise (pouw-only build) the matmul PoUW engine
///   is used because it is the only compiled engine.
/// * `Some("pouw")`: the matmul PoUW engine, requires the `pouw` feature.
/// * any other value: explicit error.
pub fn select_engine(requested: Option<&str>) -> Result<Arc<dyn ConsensusEngine>, CoreError> {
    let name = requested.unwrap_or("pow").trim().to_ascii_lowercase();
    match name.as_str() {
        "pow" => {
            #[cfg(feature = "pow")]
            {
                Ok(Arc::new(Sha256Pow))
            }
            #[cfg(not(feature = "pow"))]
            {
                #[cfg(feature = "pouw")]
                {
                    eprintln!(
                        "[consensus] binary was built without 'pow'; falling back to the compiled 'pouw' engine"
                    );
                    Ok(Arc::new(kostacon_core::consensus::PouwEngine))
                }
                #[cfg(not(feature = "pouw"))]
                {
                    compile_error!(
                        "kostacon-node requires at least one of the 'pow' (default) or 'pouw' features"
                    );
                }
            }
        }
        "pouw" => {
            #[cfg(feature = "pouw")]
            {
                Ok(Arc::new(kostacon_core::consensus::PouwEngine))
            }
            #[cfg(not(feature = "pouw"))]
            {
                Err(CoreError::Consensus(
                    "consensus = \"pouw\" requested but this binary was built without the `pouw` feature (rebuild with --features pouw)".into(),
                ))
            }
        }
        other => Err(CoreError::Consensus(format!(
            "unknown consensus engine '{other}' (expected \"pow\" or \"pouw\")"
        ))),
    }
}

/// True when `path` is a v0.2.0 encrypted wallet envelope (PBKDF2, no Argon2id
/// parameters). Used to print the v2 -> v3 transparent upgrade note.
fn wallet_is_legacy_encrypted(path: &std::path::Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    let kdf = v.get("kdf").and_then(|k| k.as_str()).unwrap_or("");
    let version = v.get("version").and_then(|x| x.as_u64()).unwrap_or(0);
    kdf != kostacon_wallet::ENCRYPTED_WALLET_KDF && (version == 2 || v.get("iterations").is_some())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportOutcome {
    Added {
        hash: Hash32,
        active_chain_changed: bool,
    },
    Known,
    Orphan {
        missing_parent: Hash32,
    },
}

struct NodeInner {
    blocks: HashMap<Hash32, Block>,
    work: HashMap<Hash32, u128>,
    children: HashMap<Hash32, Vec<Hash32>>,
    tips: HashSet<Hash32>,
    orphans: HashMap<Hash32, Block>,
    active_chain: Vec<Hash32>,
    state: ChainState,
    mempool: Mempool,
    /// Set when a reorganization deeper than FINALITY_DEPTH was refused. While
    /// set, all block imports are rejected with this reason.
    finality_halt: Option<String>,
}

impl NodeInner {
    fn with_genesis(genesis: &Block, engine: &dyn ConsensusEngine) -> Self {
        let gh = genesis.hash();
        let mut blocks = HashMap::new();
        blocks.insert(gh, genesis.clone());
        let mut work = HashMap::new();
        work.insert(gh, engine.block_work(genesis.header.difficulty_bits));
        let mut tips = HashSet::new();
        tips.insert(gh);
        let state = ChainState::from_blocks(std::slice::from_ref(genesis));
        Self {
            blocks,
            work,
            children: HashMap::new(),
            tips,
            orphans: HashMap::new(),
            active_chain: vec![gh],
            state,
            mempool: Mempool::new(),
            finality_halt: None,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct ScanOutput {
    pub txid: String,
    pub output_index: u32,
    pub height: u64,
    pub coinbase: bool,
    pub amount: u64,
    pub commitment: String,
    pub blinding: String,
    pub stealth_pub: String,
    pub spent: Option<bool>,
    pub key_image: Option<String>,
}

/// Result of scanning with a watch-only (view-key-only) wallet.
#[derive(Clone, Debug)]
pub struct WatchOnlyScan {
    pub outputs: Vec<WatchOnlyOutput>,
    pub balance: Balance,
    pub next_height: u64,
}

/// Result of scanning one wallet key pair against the active chain.
#[derive(Clone, Debug)]
pub struct WalletScan {
    pub owned: Vec<OwnedOutput>,
    pub balance: Balance,
    pub next_height: u64,
}

/// Summary returned by `importwallet` / [`NodeService::wallet_import`].
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct WalletImportInfo {
    pub address_count: u32,
    pub restore_height: u64,
    pub ring_size: usize,
    pub has_mnemonic: bool,
}

/// Result of the password-confirmed `getseed` call.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SeedReveal {
    pub seed_hex: String,
    pub mnemonic: Option<String>,
    pub restore_height: u64,
    pub encrypted_wallet: bool,
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Node-level P2P stats that the network layer cannot observe (message-level
/// Dandelion counters and headers-first counters).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct P2pNodeStats {
    pub headers_received: u64,
    pub headers_validated: u64,
    pub blocks_received: u64,
    pub blocks_accepted: u64,
    pub blocks_rejected: u64,
    pub stem_received: u64,
    pub stem_forwarded: u64,
    pub fluff_received: u64,
    pub fluff_relayed: u64,
    pub peers_gossiped: u64,
    pub peer_addrs_learned: u64,
}

pub struct NodeService {
    pub chain_id: Hash32,
    pub data_dir: PathBuf,
    pub wallet_path: PathBuf,
    engine: Arc<dyn ConsensusEngine>,
    storage: Arc<dyn Storage>,
    inner: Mutex<NodeInner>,
    wallet: Mutex<Wallet>,
    wallet_password: Mutex<Option<String>>,
    network: Mutex<Option<Weak<Network>>>,
    listen_addr: Mutex<String>,
    started_at: Instant,
    fluff_seen: Mutex<HashSet<Hash32>>,
    headers_received: AtomicU64,
    headers_validated: AtomicU64,
    blocks_received: AtomicU64,
    blocks_accepted: AtomicU64,
    blocks_rejected: AtomicU64,
    stem_received: AtomicU64,
    stem_forwarded: AtomicU64,
    fluff_received: AtomicU64,
    fluff_relayed: AtomicU64,
    peers_gossiped: AtomicU64,
    peer_addrs_learned: AtomicU64,
    cover_tx_sent: AtomicU64,
    cover_tx_skipped: AtomicU64,
    /// Value (atomic units) moved by each v0.6.0 cover self-transfer.
    cover_tx_amount: AtomicU64,
    tx_rejected: AtomicU64,
    /// Optional view-key-only wallet created via `createwatchwallet` (v0.6.0).
    watch_only: Mutex<Option<WatchOnlyRuntime>>,
}

struct WatchOnlyRuntime {
    wallet: WatchOnlyWallet,
    outputs: Vec<WatchOnlyOutput>,
}

impl NodeService {
    /// Open or initialize a node with a plaintext (development) wallet file.
    /// If storage is empty, `genesis` is validated, saved and made the active
    /// chain. If storage is non-empty, the genesis hash must match the stored
    /// chain id.
    pub fn open(
        storage: Arc<dyn Storage>,
        engine: Arc<dyn ConsensusEngine>,
        genesis: Block,
        data_dir: PathBuf,
        wallet_path: PathBuf,
        listen_addr: String,
    ) -> Result<Arc<Self>, CoreError> {
        Self::open_with_wallet_password(
            storage,
            engine,
            genesis,
            data_dir,
            wallet_path,
            listen_addr,
            None,
        )
    }

    /// Like [`NodeService::open`], but the wallet file is encrypted at rest
    /// with AES-256-GCM under `wallet_password`, using Argon2id (m=64 MiB,
    /// t=3, p=4) in the v0.3.0 wallet envelope (schema version 3). An existing
    /// encrypted wallet requires the same password; a legacy v0.2.0 PBKDF2
    /// wallet file is decrypted with the same password and transparently
    /// re-saved in the Argon2id v3 envelope on open. An existing plaintext
    /// wallet can be opened without a password and upgraded through
    /// [`NodeService::encrypt_wallet_file`]. v0.1.0 wallet files are refused
    /// with an explicit migration message.
    ///
    /// A persistent finality halt recorded in storage is restored here and
    /// keeps blocking block imports until [`NodeService::reset_finality_halt`].
    #[allow(clippy::too_many_arguments)]
    pub fn open_with_wallet_password(
        storage: Arc<dyn Storage>,
        engine: Arc<dyn ConsensusEngine>,
        genesis: Block,
        data_dir: PathBuf,
        wallet_path: PathBuf,
        listen_addr: String,
        wallet_password: Option<String>,
    ) -> Result<Arc<Self>, CoreError> {
        engine.check_supported()?;
        validate_genesis(&genesis, &*engine)?;
        let genesis_hash = genesis.hash();
        let all_blocks = storage.load_all_blocks()?;
        let inner = if all_blocks.is_empty() {
            storage.save_block(&genesis)?;
            storage.set_canonical_chain(std::slice::from_ref(&genesis))?;
            NodeInner::with_genesis(&genesis, &*engine)
        } else {
            let stored_genesis = all_blocks
                .iter()
                .find(|b| b.hash() == genesis_hash)
                .ok_or_else(|| {
                    CoreError::Storage(
                        "database was created with a different genesis block (chain id mismatch)"
                            .into(),
                    )
                })?;
            let _ = stored_genesis;
            let tip = storage.load_tip_hash()?.ok_or_else(|| {
                CoreError::Storage("database has blocks but no active tip".into())
            })?;
            Self::load_inner(all_blocks, genesis_hash, tip, &*engine)?
        };

        let mut inner = inner;
        // Persistent finality halt (v0.3.0): a halt recorded before a restart
        // stays in effect until an operator explicitly resets it.
        if let Some(record) = storage.load_finality_halt()? {
            eprintln!(
                "[chain] persistent finality halt restored from storage (height={:?}, detected_at={}): {}",
                record.height, record.detected_at, record.reason
            );
            inner.finality_halt = Some(record.reason);
        }

        // v0.6.0 persistent mempool: restore the snapshot saved by the previous
        // run, dropping expired, already-mined or now-invalid transactions.
        if let Ok(Some(snapshot)) = storage.load_mempool_snapshot() {
            let now = unix_now();
            let next_height = inner.state.height + 1;
            let kept = inner
                .mempool
                .restore_snapshot_at(&snapshot, &inner.state, next_height, now);
            eprintln!("[mempool] restored {kept} transaction(s) from persistent snapshot");
        }

        let wallet = if wallet_path.exists() {
            match &wallet_password {
                Some(pw) => {
                    let legacy_v2 = wallet_is_legacy_encrypted(&wallet_path);
                    let w = Wallet::load_encrypted(&wallet_path, pw)?;
                    if legacy_v2 {
                        // v0.2.0 PBKDF2 wallet files are transparently re-encrypted
                        // with Argon2id + AES-256-GCM (v3 envelope) on open.
                        w.save_encrypted(&wallet_path, pw)?;
                        eprintln!("[wallet] {WALLET_V2_UPGRADE_NOTE}");
                    }
                    w
                }
                None => {
                    if Wallet::is_encrypted(&wallet_path).unwrap_or(false) {
                        return Err(CoreError::Wallet(format!(
                            "wallet file {} is encrypted; set KOSTACOND_WALLET_PASSWORD (do not pass secrets on the command line) or call NodeService::open_with_wallet_password",
                            wallet_path.display()
                        )));
                    }
                    Wallet::load(&wallet_path)?
                }
            }
        } else {
            let w = Wallet::new_random();
            match &wallet_password {
                Some(pw) => w.save_encrypted(&wallet_path, pw)?,
                None => {
                    w.save(&wallet_path)?;
                    eprintln!("[wallet] {WALLET_PLAINTEXT_WARNING}");
                }
            }
            w
        };

        Ok(Arc::new(Self {
            chain_id: genesis_hash,
            data_dir,
            wallet_path,
            engine,
            storage,
            inner: Mutex::new(inner),
            wallet: Mutex::new(wallet),
            wallet_password: Mutex::new(wallet_password),
            network: Mutex::new(None),
            listen_addr: Mutex::new(listen_addr),
            started_at: Instant::now(),
            fluff_seen: Mutex::new(HashSet::new()),
            headers_received: AtomicU64::new(0),
            headers_validated: AtomicU64::new(0),
            blocks_received: AtomicU64::new(0),
            blocks_accepted: AtomicU64::new(0),
            blocks_rejected: AtomicU64::new(0),
            stem_received: AtomicU64::new(0),
            stem_forwarded: AtomicU64::new(0),
            fluff_received: AtomicU64::new(0),
            fluff_relayed: AtomicU64::new(0),
            peers_gossiped: AtomicU64::new(0),
            peer_addrs_learned: AtomicU64::new(0),
            cover_tx_sent: AtomicU64::new(0),
            cover_tx_skipped: AtomicU64::new(0),
            cover_tx_amount: AtomicU64::new(COVER_TRAFFIC_AMOUNT),
            tx_rejected: AtomicU64::new(0),
            watch_only: Mutex::new(None),
        }))
    }

    fn load_inner(
        all_blocks: Vec<Block>,
        genesis_hash: Hash32,
        committed_tip: Hash32,
        engine: &dyn ConsensusEngine,
    ) -> Result<NodeInner, CoreError> {
        let map: HashMap<Hash32, Block> = all_blocks.into_iter().map(|b| (b.hash(), b)).collect();
        if !map.contains_key(&genesis_hash) {
            return Err(CoreError::Storage(
                "genesis block missing from database".into(),
            ));
        }
        // Build child adjacency from parent pointers.
        let mut children: HashMap<Hash32, Vec<Hash32>> = HashMap::new();
        for (h, b) in &map {
            if *h != genesis_hash {
                children.entry(b.header.prev_hash).or_default().push(*h);
            }
        }
        // Traverse from genesis to compute reachable blocks, work and tips.
        let mut blocks: HashMap<Hash32, Block> = HashMap::new();
        let mut work: HashMap<Hash32, u128> = HashMap::new();
        let mut tips: HashSet<Hash32> = HashSet::new();
        let genesis = map.get(&genesis_hash).unwrap();
        blocks.insert(genesis_hash, genesis.clone());
        work.insert(
            genesis_hash,
            engine.block_work(genesis.header.difficulty_bits),
        );
        let mut queue = VecDeque::from([genesis_hash]);
        while let Some(parent) = queue.pop_front() {
            let kids = children.get(&parent).cloned().unwrap_or_default();
            if kids.is_empty() {
                tips.insert(parent);
            }
            for child in kids {
                if let Some(cb) = map.get(&child) {
                    if blocks.contains_key(&child) {
                        continue;
                    }
                    blocks.insert(child, cb.clone());
                    let pw = *work.get(&parent).unwrap_or(&0);
                    work.insert(
                        child,
                        pw.saturating_add(engine.block_work(cb.header.difficulty_bits)),
                    );
                    queue.push_back(child);
                }
            }
        }
        if !blocks.contains_key(&committed_tip) {
            return Err(CoreError::Storage(
                "stored tip is not connected to genesis".into(),
            ));
        }
        let mut active_chain = Vec::new();
        let mut cur = committed_tip;
        loop {
            active_chain.push(cur);
            if cur == genesis_hash {
                break;
            }
            let b = blocks
                .get(&cur)
                .ok_or_else(|| CoreError::Storage("broken parent chain at tip".into()))?;
            cur = b.header.prev_hash;
            if active_chain.len() > blocks.len() + 1 {
                return Err(CoreError::Storage(
                    "cycle in stored block parent links".into(),
                ));
            }
        }
        active_chain.reverse();
        let active_blocks: Vec<Block> = active_chain
            .iter()
            .map(|h| blocks.get(h).cloned().unwrap())
            .collect();
        let state = ChainState::from_blocks(&active_blocks);
        Ok(NodeInner {
            blocks,
            work,
            children,
            tips,
            orphans: HashMap::new(),
            active_chain,
            state,
            mempool: Mempool::new(),
            finality_halt: None,
        })
    }

    /// Persist the mempool snapshot to node storage (best effort; logs on error).
    fn persist_mempool(&self, inner: &NodeInner) {
        if let Err(e) = self
            .storage
            .save_mempool_snapshot(&inner.mempool.snapshot())
        {
            eprintln!("[mempool] WARNING: failed to persist mempool snapshot: {e}");
        }
    }

    /// Persist the mempool snapshot explicitly (used by tests/operator tooling).
    pub fn persist_mempool_now(&self) {
        if let Ok(inner) = self.inner.lock() {
            self.persist_mempool(&inner);
        }
    }

    /// Persist current peer reputation records to storage (schema v4).
    pub fn persist_peer_scores(&self) {
        let Some(net) = self.network() else {
            return;
        };
        let records: Vec<kostacon_core::storage::PeerScoreRecord> = net
            .peer_scoring_snapshot()
            .into_iter()
            .map(|p| kostacon_core::storage::PeerScoreRecord {
                addr: p.addr,
                score: p.score,
                events: p.events,
                banned_until: p.banned_until,
                updated_at: p.updated_at,
            })
            .collect();
        if let Err(e) = self.storage.save_peer_scores(&records) {
            eprintln!("[net] WARNING: failed to persist peer scores: {e}");
        }
    }

    /// Snapshot of peer reputation records (diagnostics / RPC).
    pub fn peer_score_snapshot(&self) -> Vec<kostacon_core::storage::PeerScoreRecord> {
        self.network()
            .map(|net| {
                net.peer_scoring_snapshot()
                    .into_iter()
                    .map(|p| kostacon_core::storage::PeerScoreRecord {
                        addr: p.addr,
                        score: p.score,
                        events: p.events,
                        banned_until: p.banned_until,
                        updated_at: p.updated_at,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn set_network(&self, network: &Arc<Network>) {
        // Restore persisted peer reputation before accepting connections.
        if let Ok(records) = self.storage.load_peer_scores() {
            if !records.is_empty() {
                let scores: Vec<kostacon_net::PeerScore> = records
                    .into_iter()
                    .map(|r| kostacon_net::PeerScore {
                        addr: r.addr,
                        score: r.score,
                        events: r.events,
                        banned_until: r.banned_until,
                        updated_at: r.updated_at,
                    })
                    .collect();
                network.load_peer_scores(&scores);
            }
        }
        if let Ok(mut g) = self.network.lock() {
            *g = Some(Arc::downgrade(network));
        }
    }

    pub fn set_listen_addr(&self, addr: &str) {
        if let Ok(mut g) = self.listen_addr.lock() {
            *g = addr.to_string();
        }
    }

    /// Public accessor for the P2P network handle (used by RPC peer management).
    pub fn network_handle(&self) -> Option<Arc<Network>> {
        self.network()
    }

    fn network(&self) -> Option<Arc<Network>> {
        self.network
            .lock()
            .ok()
            .and_then(|g| g.as_ref().and_then(|w| w.upgrade()))
    }

    pub fn broadcast(&self, msg: &Message) {
        if let Some(net) = self.network() {
            net.broadcast(msg);
        }
    }

    pub fn engine_name(&self) -> String {
        self.engine.name().to_string()
    }

    /// True when the node is running the matmul PoUW engine.
    pub fn engine_is_pouw(&self) -> bool {
        self.engine.is_pouw()
    }

    pub fn uptime_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub fn height(&self) -> u64 {
        self.inner.lock().map(|i| i.state.height).unwrap_or(0)
    }

    pub fn tip_hash(&self) -> Hash32 {
        self.inner
            .lock()
            .map(|i| i.state.tip_hash)
            .unwrap_or([0u8; 32])
    }

    /// Ages (in blocks, relative to `next_height`) of every ring member of
    /// `tx`, grouped by input. Used by diagnostics/privacy tests to compare
    /// the empirical age distribution of decoy rings without revealing which
    /// member is real. Returns `None` for unknown outpoints.
    pub fn ring_member_ages(
        &self,
        tx: &Transaction,
        next_height: u64,
    ) -> Result<Vec<Vec<Option<u64>>>, CoreError> {
        let inner = self
            .inner
            .lock()
            .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
        Ok(tx
            .inputs
            .iter()
            .map(|input| {
                input
                    .ring
                    .iter()
                    .map(|op: &OutPoint| {
                        inner
                            .state
                            .outputs
                            .get(op)
                            .map(|meta| next_height.saturating_sub(meta.height))
                    })
                    .collect()
            })
            .collect())
    }

    pub fn block_count(&self) -> u64 {
        self.height().saturating_add(1)
    }

    /// Reason the node halted after a too-deep reorganization attempt, if any.
    /// Restored from persistent storage on startup.
    pub fn finality_halt(&self) -> Option<String> {
        self.inner.lock().ok().and_then(|i| i.finality_halt.clone())
    }

    /// Full persisted finality-halt record (reason, candidate tip hash/height,
    /// detection time), if the node is halted.
    pub fn finality_halt_record(&self) -> Option<FinalityHaltRecord> {
        let _ = self.finality_halt()?;
        self.storage
            .load_finality_halt()
            .ok()
            .flatten()
            .or_else(|| {
                self.finality_halt().map(|reason| FinalityHaltRecord {
                    reason,
                    block_hash: None,
                    height: None,
                    detected_at: 0,
                })
            })
    }

    /// Operator escape hatch for a persistent finality halt. Requires the
    /// exact confirmation phrase [`FINALITY_HALT_RESET_PHRASE`]; anything else
    /// is rejected. Clears the in-memory flag and the persisted record. The
    /// node stays on its current active chain; blocks that were refused while
    /// halted are not automatically re-requested (the operator should verify
    /// the chain against an independent source, see `docs/TESTNET.md`).
    pub fn reset_finality_halt(
        &self,
        confirmation: &str,
    ) -> Result<Option<FinalityHaltRecord>, CoreError> {
        if confirmation.trim() != FINALITY_HALT_RESET_PHRASE {
            return Err(CoreError::Wallet(format!(
                "resetfinalityhalt requires confirmation phrase \"{FINALITY_HALT_RESET_PHRASE}\" (got \"{}\"); investigate the halt first, see docs/TESTNET.md",
                confirmation.trim()
            )));
        }
        let previous = self.finality_halt_record();
        self.storage.clear_finality_halt()?;
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
        inner.finality_halt = None;
        drop(inner);
        eprintln!(
            "[chain] finality halt cleared by operator (was_halted={})",
            previous.is_some()
        );
        Ok(previous)
    }

    pub fn mempool_len(&self) -> usize {
        self.inner.lock().map(|i| i.mempool.len()).unwrap_or(0)
    }

    /// Transaction ids currently waiting in the mempool, in inclusion order
    /// (fee tier descending, arrival ascending).
    pub fn mempool_txids(&self) -> Vec<Hash32> {
        self.inner
            .lock()
            .map(|i| i.mempool.ordered_txids())
            .unwrap_or_default()
    }

    pub fn mempool_entries(&self) -> Vec<MempoolEntryInfo> {
        self.inner
            .lock()
            .map(|i| i.mempool.entries_in_order())
            .unwrap_or_default()
    }

    pub fn mempool_entry(&self, txid: &Hash32) -> Option<MempoolEntryInfo> {
        self.inner
            .lock()
            .ok()
            .and_then(|i| i.mempool.entry_info(txid))
    }

    pub fn mempool_bytes(&self) -> usize {
        self.inner
            .lock()
            .map(|i| i.mempool.total_bytes())
            .unwrap_or(0)
    }

    pub fn peer_count(&self) -> usize {
        self.network().map(|n| n.peer_count()).unwrap_or(0)
    }

    pub fn peers_info(&self) -> Vec<PeerInfo> {
        self.network().map(|n| n.peers_info()).unwrap_or_default()
    }

    pub fn network_stats(&self) -> Option<kostacon_net::network::NetworkStats> {
        self.network().map(|n| n.stats())
    }

    pub fn p2p_node_stats(&self) -> P2pNodeStats {
        P2pNodeStats {
            headers_received: self.headers_received.load(Ordering::Relaxed),
            headers_validated: self.headers_validated.load(Ordering::Relaxed),
            blocks_received: self.blocks_received.load(Ordering::Relaxed),
            blocks_accepted: self.blocks_accepted.load(Ordering::Relaxed),
            blocks_rejected: self.blocks_rejected.load(Ordering::Relaxed),
            stem_received: self.stem_received.load(Ordering::Relaxed),
            stem_forwarded: self.stem_forwarded.load(Ordering::Relaxed),
            fluff_received: self.fluff_received.load(Ordering::Relaxed),
            fluff_relayed: self.fluff_relayed.load(Ordering::Relaxed),
            peers_gossiped: self.peers_gossiped.load(Ordering::Relaxed),
            peer_addrs_learned: self.peer_addrs_learned.load(Ordering::Relaxed),
        }
    }

    /// Number of transaction submissions rejected by the service (mempool
    /// validation, duplicate/spent key image, finality halt, malformed proof,
    /// or a stem/fluff transaction rejected on relay). Parse errors before the
    /// service layer are not counted.
    pub fn tx_rejected_count(&self) -> u64 {
        self.tx_rejected.load(Ordering::Relaxed)
    }

    /// Average wall interval between consecutive active-chain blocks over the
    /// most recent up to 20 intervals. Returns 0.0 if fewer than two blocks
    /// exist. This is a chain-timestamp gauge; it is not used for consensus.
    pub fn average_block_time_secs(&self) -> f64 {
        let Ok(inner) = self.inner.lock() else {
            return 0.0;
        };
        let chain = &inner.active_chain;
        if chain.len() < 2 {
            return 0.0;
        }
        let total = chain.len();
        let intervals = (total - 1).min(20);
        let first = total - 1 - intervals;
        let mut sum = 0u64;
        for pair in chain[first..].windows(2) {
            let (Some(a), Some(b)) = (inner.blocks.get(&pair[0]), inner.blocks.get(&pair[1]))
            else {
                continue;
            };
            sum = sum.saturating_add(b.header.timestamp.saturating_sub(a.header.timestamp));
        }
        sum as f64 / intervals as f64
    }

    /// Interval between the tip and its parent in chain timestamps, or 0.0 if
    /// the chain has only genesis.
    pub fn last_block_time_secs(&self) -> f64 {
        let Ok(inner) = self.inner.lock() else {
            return 0.0;
        };
        let chain = &inner.active_chain;
        if chain.len() < 2 {
            return 0.0;
        }
        let (Some(parent), Some(tip)) = (
            inner.blocks.get(&chain[chain.len() - 2]),
            inner.blocks.get(&chain[chain.len() - 1]),
        ) else {
            return 0.0;
        };
        tip.header.timestamp.saturating_sub(parent.header.timestamp) as f64
    }

    pub fn next_difficulty_bits(&self) -> u32 {
        let Ok(inner) = self.inner.lock() else {
            return 0;
        };
        let Some(tip) = inner.active_chain.last() else {
            return 0;
        };
        let headers = headers_for_chain(&inner, *tip).unwrap_or_default();
        self.engine.expected_difficulty_bits(&headers)
    }

    pub fn get_block_by_height(&self, height: u64) -> Option<Block> {
        let inner = self.inner.lock().ok()?;
        let h = *inner.active_chain.get(height as usize)?;
        inner.blocks.get(&h).cloned()
    }

    pub fn get_block_by_hash(&self, hash: &Hash32) -> Option<Block> {
        let inner = self.inner.lock().ok()?;
        inner.blocks.get(hash).cloned()
    }

    pub fn get_blocks_from_height(&self, from_height: u64, limit: u32) -> Vec<Block> {
        let Ok(inner) = self.inner.lock() else {
            return Vec::new();
        };
        let limit = limit.min(512) as usize;
        let mut out = Vec::new();
        let start = from_height as usize;
        if start >= inner.active_chain.len() {
            return out;
        }
        for h in inner.active_chain.iter().skip(start).take(limit) {
            if let Some(b) = inner.blocks.get(h) {
                out.push(b.clone());
            }
        }
        out
    }

    /// Active-chain headers starting at `from_height` (for `GetHeaders`).
    pub fn get_headers_from_height(&self, from_height: u64, limit: u32) -> Vec<BlockHeader> {
        let Ok(inner) = self.inner.lock() else {
            return Vec::new();
        };
        let limit = limit.min(MAX_HEADER_BATCH as u32) as usize;
        let start = from_height as usize;
        if start >= inner.active_chain.len() {
            return Vec::new();
        }
        inner
            .active_chain
            .iter()
            .skip(start)
            .take(limit)
            .filter_map(|h| inner.blocks.get(h).map(|b| b.header.clone()))
            .collect()
    }

    /// Find a transaction in the active chain or mempool.
    /// Returns `(tx, block_height_if_confirmed, block_hash_if_confirmed)`.
    pub fn find_transaction(
        &self,
        txid: &Hash32,
    ) -> Option<(Transaction, Option<u64>, Option<Hash32>)> {
        let inner = self.inner.lock().ok()?;
        for bh in inner.active_chain.iter().rev() {
            if let Some(block) = inner.blocks.get(bh) {
                for tx in &block.transactions {
                    if &tx.txid() == txid {
                        return Some((tx.clone(), Some(block.header.height), Some(*bh)));
                    }
                }
            }
        }
        inner.mempool.get(txid).map(|tx| (tx.clone(), None, None))
    }

    /// SPV inclusion proof for a confirmed transaction on the active chain
    /// (v0.3.0). Returns `None` when the txid is unknown or only in the mempool.
    /// The branch is built over the canonical txid list; `merkle_root` comes
    /// from the block header and is cross-checked against the branch root.
    pub fn transaction_proof(&self, txid: &Hash32) -> Option<TxProof> {
        let inner = self.inner.lock().ok()?;
        for bh in inner.active_chain.iter().rev() {
            let Some(block) = inner.blocks.get(bh) else {
                continue;
            };
            let txids = block.txids();
            let Some(idx) = txids.iter().position(|t| t == txid) else {
                continue;
            };
            let (branch, root) = merkle_branch(&txids, idx)?;
            if root != block.header.merkle_root {
                return None;
            }
            return Some(TxProof {
                tx: block.transactions[idx].clone(),
                block_hash: *bh,
                block_height: block.header.height,
                leaf_index: idx as u32,
                tx_count: txids.len() as u32,
                branch,
                merkle_root: block.header.merkle_root,
            });
        }
        None
    }

    pub fn active_blocks_snapshot(&self) -> Vec<Block> {
        let Ok(inner) = self.inner.lock() else {
            return Vec::new();
        };
        inner
            .active_chain
            .iter()
            .filter_map(|h| inner.blocks.get(h).cloned())
            .collect()
    }

    pub fn key_images_snapshot(&self) -> HashSet<[u8; 32]> {
        self.inner
            .lock()
            .map(|i| i.state.key_images.clone())
            .unwrap_or_default()
    }

    // ------------------------------------------------------------------
    // Diagnostics helpers
    // ------------------------------------------------------------------

    pub fn storage_integrity_check(&self) -> Result<String, CoreError> {
        self.storage.integrity_check()
    }

    pub fn storage_schema_version(&self) -> Result<Option<String>, CoreError> {
        self.storage.get_meta("schema_version")
    }

    pub fn prune_noncanonical_below(&self, height: u64) -> Result<usize, CoreError> {
        self.storage.prune_noncanonical_below(height)
    }

    /// Known block count including side branches (in memory).
    pub fn known_block_count(&self) -> usize {
        self.inner.lock().map(|i| i.blocks.len()).unwrap_or(0)
    }

    /// Number of known side-branch tips other than the active tip.
    pub fn side_tip_count(&self) -> usize {
        self.inner
            .lock()
            .map(|i| i.tips.len().saturating_sub(1))
            .unwrap_or(0)
    }

    // ------------------------------------------------------------------
    // Import and fork choice
    // ------------------------------------------------------------------

    fn validate_against_parent(&self, inner: &NodeInner, block: &Block) -> Result<(), CoreError> {
        let parent_hash = block.header.prev_hash;
        let headers = headers_for_chain(inner, parent_hash)?;
        let parent_state = if Some(&parent_hash) == inner.active_chain.last() {
            inner.state.clone()
        } else {
            let chain = blocks_for_chain(inner, parent_hash)?;
            ChainState::from_blocks(&chain)
        };
        validate_block(
            block,
            &headers,
            &parent_state,
            &*self.engine,
            Some(unix_now()),
        )
    }

    fn insert_connected(&self, inner: &mut NodeInner, block: &Block, parent_work: u128) -> Hash32 {
        let hash = block.hash();
        let parent = block.header.prev_hash;
        let w = parent_work.saturating_add(self.engine.block_work(block.header.difficulty_bits));
        inner.work.insert(hash, w);
        inner.blocks.insert(hash, block.clone());
        inner.children.entry(parent).or_default().push(hash);
        inner.tips.remove(&parent);
        inner.tips.insert(hash);
        hash
    }

    fn import_block_locked(
        &self,
        inner: &mut NodeInner,
        block: Block,
        now: u64,
    ) -> Result<ImportOutcome, CoreError> {
        if let Some(reason) = &inner.finality_halt {
            return Err(CoreError::Consensus(format!(
                "node is halted after a finality-depth reorganization attempt: {reason}"
            )));
        }
        let hash = block.hash();
        if inner.blocks.contains_key(&hash) {
            return Ok(ImportOutcome::Known);
        }
        if block.header.height == 0 {
            return Err(CoreError::InvalidBlock("unexpected genesis block".into()));
        }
        let parent_hash = block.header.prev_hash;
        if !inner.blocks.contains_key(&parent_hash) {
            let is_new = inner.orphans.insert(hash, block).is_none();
            if is_new {
                eprintln!(
                    "[chain] orphan block {} height {} waiting for parent {}",
                    &hex_encode(&hash)[..16],
                    inner
                        .orphans
                        .get(&hash)
                        .map(|b| b.header.height)
                        .unwrap_or(0),
                    &hex_encode(&parent_hash)[..16]
                );
            }
            return Ok(ImportOutcome::Orphan {
                missing_parent: parent_hash,
            });
        }

        // Validate the directly submitted block.
        let headers = headers_for_chain(inner, parent_hash)?;
        let parent_state = if Some(&parent_hash) == inner.active_chain.last() {
            inner.state.clone()
        } else {
            let chain = blocks_for_chain(inner, parent_hash)?;
            ChainState::from_blocks(&chain)
        };
        validate_block(&block, &headers, &parent_state, &*self.engine, Some(now))?;
        let parent_work = *inner.work.get(&parent_hash).unwrap_or(&0);
        self.insert_connected(inner, &block, parent_work);
        self.storage.save_block(&block)?;
        eprintln!(
            "[chain] accepted block height={} hash={}",
            block.header.height,
            &hex_encode(&hash)[..16]
        );

        // Attach any orphans that now connect.
        let mut queue = VecDeque::from([hash]);
        while let Some(attached_hash) = queue.pop_front() {
            let waiting: Vec<Hash32> = inner
                .orphans
                .iter()
                .filter(|(_, b)| b.header.prev_hash == attached_hash)
                .map(|(h, _)| *h)
                .collect();
            for oh in waiting {
                let Some(ob) = inner.orphans.remove(&oh) else {
                    continue;
                };
                match self.validate_against_parent(inner, &ob) {
                    Ok(()) => {
                        let pw = *inner.work.get(&attached_hash).unwrap_or(&0);
                        self.insert_connected(inner, &ob, pw);
                        self.storage.save_block(&ob)?;
                        eprintln!(
                            "[chain] attached orphan block height={} hash={}",
                            ob.header.height,
                            &hex_encode(&oh)[..16]
                        );
                        queue.push_back(oh);
                    }
                    Err(e) => {
                        eprintln!(
                            "[chain] dropping invalid orphan {}: {e}",
                            &hex_encode(&oh)[..16]
                        );
                    }
                }
            }
        }

        // Fork choice by cumulative work, tie-break by lower hash.
        let active_tip = *inner
            .active_chain
            .last()
            .ok_or_else(|| CoreError::Storage("empty active chain".into()))?;
        let Some(best) = best_tip(inner) else {
            return Ok(ImportOutcome::Added {
                hash,
                active_chain_changed: false,
            });
        };
        let mut active_chain_changed = false;
        if best != active_tip {
            let new_chain_hashes = chain_hashes(inner, best)?;
            let common = new_chain_hashes
                .iter()
                .zip(inner.active_chain.iter())
                .take_while(|(a, b)| a == b)
                .count();
            let depth = inner.active_chain.len().saturating_sub(common) as u64;
            let is_reorg = !new_chain_hashes.starts_with(&inner.active_chain);

            // Finality-depth guard: refuse and halt on a too-deep reorganization.
            if depth > FINALITY_DEPTH {
                let old_tip = inner.active_chain.last().copied().unwrap_or([0u8; 32]);
                let new_tip = *new_chain_hashes.last().unwrap_or(&[0u8; 32]);
                let msg = format!(
                    "reorganization depth {depth} from old tip {} (height {}) to candidate tip {} (height {}) exceeds FINALITY_DEPTH {FINALITY_DEPTH}; refusing to reorganize automatically (possible chain split or attack). Node halted: investigate and resync manually.",
                    &hex_encode(&old_tip)[..16],
                    inner.state.height,
                    &hex_encode(&new_tip)[..16],
                    new_chain_hashes.len().saturating_sub(1),
                );
                inner.finality_halt = Some(msg.clone());
                let record = FinalityHaltRecord {
                    reason: msg.clone(),
                    block_hash: Some(hex_encode(&new_tip)),
                    height: Some(new_chain_hashes.len().saturating_sub(1) as u64),
                    detected_at: now,
                };
                if let Err(e) = self.storage.save_finality_halt(&record) {
                    eprintln!("[chain] ERROR: failed to persist finality halt record: {e}");
                }
                eprintln!("[chain] WARNING: {msg}");
                return Err(CoreError::Consensus(format!("finality halt: {msg}")));
            }

            let new_blocks: Vec<Block> = new_chain_hashes
                .iter()
                .map(|h| inner.blocks[h].clone())
                .collect();
            let new_state = ChainState::from_blocks(&new_blocks);
            let old_blocks = blocks_for_chain(inner, active_tip)?;

            // Persist the new canonical chain before exposing it in memory.
            self.storage.set_canonical_chain(&new_blocks)?;

            // Candidate mempool: current pending txs plus non-coinbase txs from
            // disconnected old blocks. Txs in the new active chain are dropped by
            // validation as duplicates.
            let mut candidates = inner.mempool.transactions_in_order();
            for blk in old_blocks.iter() {
                for tx in blk.transactions.iter().skip(1) {
                    if !new_state.txids.contains(&tx.txid()) {
                        candidates.push(tx.clone());
                    }
                }
            }
            inner.active_chain = new_chain_hashes;
            inner.state = new_state;
            let next_height = inner.state.height + 1;
            let mut new_pool = Mempool::new();
            new_pool.rebuild(candidates, &inner.state, next_height);
            inner.mempool = new_pool;
            self.persist_mempool(inner);
            active_chain_changed = true;
            eprintln!(
                "[chain] active tip height={} hash={} (reorg={} depth={})",
                inner.state.height,
                &hex_encode(&inner.state.tip_hash)[..16],
                is_reorg,
                depth
            );
        }

        Ok(ImportOutcome::Added {
            hash,
            active_chain_changed,
        })
    }

    /// Import a block from any source. Does not broadcast; callers decide.
    pub fn import_block(&self, block: Block) -> Result<ImportOutcome, CoreError> {
        let now = unix_now();
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
        self.import_block_locked(&mut inner, block, now)
    }

    fn import_from_peer(&self, block: Block) -> Vec<Message> {
        let hash = block.hash();
        let now = unix_now();
        self.blocks_received.fetch_add(1, Ordering::Relaxed);
        let outcome = {
            let Ok(mut inner) = self.inner.lock() else {
                return Vec::new();
            };
            self.import_block_locked(&mut inner, block.clone(), now)
        };
        match outcome {
            Ok(ImportOutcome::Added { .. }) => {
                self.blocks_accepted.fetch_add(1, Ordering::Relaxed);
                // Dandelion++ epoch rotation by observed blocks (v0.3.0).
                if let Some(net) = self.network() {
                    net.note_block_height(self.height());
                }
                self.broadcast(&Message::NewBlock { block });
                Vec::new()
            }
            Ok(ImportOutcome::Known) => Vec::new(),
            Ok(ImportOutcome::Orphan { missing_parent }) => {
                eprintln!(
                    "[chain] requested missing parent {} for block {}",
                    &hex_encode(&missing_parent)[..16],
                    &hex_encode(&hash)[..16]
                );
                vec![Message::GetBlock {
                    hash: missing_parent,
                }]
            }
            Err(e) => {
                self.blocks_rejected.fetch_add(1, Ordering::Relaxed);
                eprintln!("[chain] rejected block {}: {e}", &hex_encode(&hash)[..16]);
                Vec::new()
            }
        }
    }

    // ------------------------------------------------------------------
    // Transactions and mining
    // ------------------------------------------------------------------

    /// Validate and add a transaction to the mempool. With `broadcast = true`
    /// it is relayed via Dandelion++ (`StemTx` to one outbound peer, or
    /// `FluffTx` to all when selected/needed).
    pub fn submit_transaction(
        &self,
        tx: Transaction,
        broadcast: bool,
    ) -> Result<Hash32, CoreError> {
        let result = self.submit_transaction_inner(tx, broadcast);
        if result.is_err() {
            self.tx_rejected.fetch_add(1, Ordering::Relaxed);
        }
        result
    }

    fn submit_transaction_inner(
        &self,
        tx: Transaction,
        broadcast: bool,
    ) -> Result<Hash32, CoreError> {
        let txid = tx.txid();
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
            if let Some(reason) = &inner.finality_halt {
                return Err(CoreError::Consensus(format!(
                    "node is halted after a finality-depth reorganization attempt: {reason}"
                )));
            }
            let next_height = inner.state.height + 1;
            {
                let NodeInner { mempool, state, .. } = &mut *inner;
                mempool.add(tx.clone(), state, next_height)?;
            }
            self.persist_mempool(&inner);
            eprintln!(
                "[mempool] accepted tx {} tier={} size={} bytes",
                &hex_encode(&txid)[..16],
                tx.fee_tier,
                tx.weight_bytes()
            );
        }
        if broadcast {
            if let Some(net) = self.network() {
                let fluffed_directly = net.relay_transaction(&tx, true);
                if fluffed_directly {
                    if let Ok(mut seen) = self.fluff_seen.lock() {
                        if seen.len() > 100_000 {
                            seen.clear();
                        }
                        seen.insert(txid);
                    }
                }
            }
        }
        Ok(txid)
    }

    /// Mine one block paying the subsidy to `address`, including valid mempool
    /// transactions (ordered by fee tier, then arrival). Retries if another
    /// block changes the tip while hashing.
    pub fn mine_one(&self, address: &Address) -> Result<Hash32, CoreError> {
        self.mine_one_at(address, None)
    }

    /// Like [`NodeService::mine_one`], but with an optional explicit block
    /// timestamp (clamped to be >= parent timestamp). Tests use this to keep
    /// PoUW timestamps ~`POUW_TARGET_BLOCK_TIME_SECS` apart so difficulty stays
    /// stable instead of treating sub-second test blocks as infinitely fast.
    /// Validation still bounds timestamps to `now + MAX_FUTURE_DRIFT_SECS`.
    pub fn mine_one_at(
        &self,
        address: &Address,
        timestamp_override: Option<u64>,
    ) -> Result<Hash32, CoreError> {
        self.engine.check_supported()?;
        address.validate()?;
        if let Some(reason) = self.finality_halt() {
            return Err(CoreError::Consensus(format!(
                "node is halted after a finality-depth reorganization attempt: {reason}"
            )));
        }
        for _attempt in 0..8 {
            let snapshot = {
                let inner = self
                    .inner
                    .lock()
                    .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
                let tip_hash = *inner
                    .active_chain
                    .last()
                    .ok_or_else(|| CoreError::Storage("empty active chain".into()))?;
                let tip = inner
                    .blocks
                    .get(&tip_hash)
                    .ok_or_else(|| CoreError::Storage("missing tip block".into()))?;
                let headers = headers_for_chain(&inner, tip_hash)?;
                let bits = self.engine.expected_difficulty_bits(&headers);
                let txs = inner.mempool.transactions_in_order();
                (
                    tip_hash,
                    tip.header.height + 1,
                    tip.header.timestamp,
                    bits,
                    txs,
                )
            };
            let (prev_hash, height, prev_ts, bits, selected) = snapshot;
            let coinbase = build_coinbase(height, address, block_subsidy(height))?;
            let mut txs = Vec::with_capacity(1 + selected.len());
            txs.push(coinbase);
            txs.extend(selected);
            let ts = timestamp_override.unwrap_or_else(unix_now).max(prev_ts);
            let mut header = Block::header_with_root(height, prev_hash, ts, bits, txs.clone());
            header.version = BLOCK_VERSION;
            header.nonce = 0;
            let mut block = Block {
                header,
                transactions: txs,
            };
            self.engine.mine(&mut block.header)?;
            let hash = block.hash();
            eprintln!(
                "[miner] mined height={} hash={} txs={} bits={} nonce={}",
                height,
                &hex_encode(&hash)[..16],
                block.transactions.len(),
                bits,
                block.header.nonce
            );

            let now = unix_now();
            let outcome = {
                let mut inner = self
                    .inner
                    .lock()
                    .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
                if inner.active_chain.last() != Some(&prev_hash) {
                    None
                } else {
                    Some(self.import_block_locked(&mut inner, block.clone(), now))
                }
            };
            match outcome {
                None => continue, // tip changed while mining: retry on the new tip
                Some(Ok(ImportOutcome::Added { .. })) => {
                    if let Some(net) = self.network() {
                        net.note_block_height(self.height());
                    }
                    self.broadcast(&Message::NewBlock { block });
                    return Ok(hash);
                }
                Some(Ok(ImportOutcome::Known)) => return Ok(hash),
                Some(Ok(ImportOutcome::Orphan { .. })) => continue,
                Some(Err(e)) => {
                    let tip_now = self.tip_hash();
                    if tip_now != prev_hash {
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        Err(CoreError::Consensus(
            "could not mine a stable block after retries".into(),
        ))
    }

    pub fn mine_blocks(&self, address: &Address, count: u64) -> Result<Vec<Hash32>, CoreError> {
        let mut out = Vec::new();
        for _ in 0..count {
            out.push(self.mine_one(address)?);
        }
        Ok(out)
    }

    // ------------------------------------------------------------------
    // Wallet methods
    // ------------------------------------------------------------------

    fn save_wallet(&self, w: &Wallet) -> Result<(), CoreError> {
        let pw = self
            .wallet_password
            .lock()
            .map_err(|_| CoreError::Wallet("wallet password mutex poisoned".into()))?
            .clone();
        match pw {
            Some(pw) => w.save_encrypted(&self.wallet_path, &pw),
            None => w.save(&self.wallet_path),
        }
    }

    pub fn wallet_is_encrypted(&self) -> bool {
        Wallet::is_encrypted(&self.wallet_path).unwrap_or(false)
    }

    /// Upgrade a plaintext wallet file to an encrypted v2 file using
    /// `password` and switch this service to encrypted persistence. Also used
    /// to rotate the password of an already-encrypted wallet that the service
    /// opened successfully. Refuses an empty password.
    pub fn encrypt_wallet_file(&self, password: &str) -> Result<(), CoreError> {
        if password.is_empty() {
            return Err(CoreError::Wallet(
                "wallet password must not be empty".into(),
            ));
        }
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        w.save_encrypted(&self.wallet_path, password)?;
        let mut guard = self
            .wallet_password
            .lock()
            .map_err(|_| CoreError::Wallet("wallet password mutex poisoned".into()))?;
        *guard = Some(password.to_string());
        Ok(())
    }

    /// Seed the wallet from a BIP39 mnemonic (restore path) and persist it.
    /// The restored wallet must be reopened or addressed via `getnewaddress`
    /// before spending. Existing wallet files are never overwritten by
    /// accident: the caller must ensure the wallet file was absent or has
    /// already been backed up.
    pub fn wallet_restore_from_mnemonic(
        &self,
        phrase: &str,
        passphrase: &str,
    ) -> Result<[u8; 32], CoreError> {
        self.wallet_restore_from_mnemonic_at(phrase, passphrase, 0)
    }

    /// v0.3.0 seed restore with a birth height (`start_height` = first block
    /// that may contain wallet outputs; 0 means a full scan from genesis). The
    /// restored wallet persists `restore_height`, so `wallet_scan` skips
    /// blocks below it.
    pub fn wallet_restore_from_mnemonic_at(
        &self,
        phrase: &str,
        passphrase: &str,
        start_height: u64,
    ) -> Result<[u8; 32], CoreError> {
        use sha2::{Digest, Sha256};
        let restored = Wallet::from_mnemonic_at(phrase, passphrase, start_height)?;
        let fingerprint: [u8; 32] = Sha256::digest(restored.seed_hex().as_bytes()).into();
        let mut w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        *w = restored;
        self.save_wallet(&w)?;
        Ok(fingerprint)
    }

    /// Subaddress table of the embedded wallet (index, encoded address, major,
    /// minor, is_subaddress). Index 0 is the main address `(0, 0)`.
    pub fn wallet_subaddresses(&self) -> Result<Vec<SubaddressView>, CoreError> {
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        Ok(w.subaddress_views())
    }

    /// Export transaction history of the embedded wallet as records.
    pub fn wallet_history(&self) -> Result<Vec<HistoryRecord>, CoreError> {
        let scan = self.wallet_scan()?;
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        Ok(w.history_records(&scan.owned))
    }

    /// Export transaction history as CSV (header: `txid,output_index,
    /// address_index,kind,amount_atomic,amount_kst,height,unlock_height,spent,
    /// key_image`).
    pub fn wallet_history_csv(&self) -> Result<String, CoreError> {
        let scan = self.wallet_scan()?;
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        Ok(w.history_csv(&scan.owned))
    }

    /// Export transaction history as pretty JSON.
    pub fn wallet_history_json(&self) -> Result<String, CoreError> {
        let scan = self.wallet_scan()?;
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        w.history_json(&scan.owned)
    }

    /// Encrypt the whole wallet (seed, mnemonic, next index, restore height)
    /// as a portable backup string under `password` using Argon2id +
    /// AES-256-GCM. The backup can be restored on another node with
    /// [`NodeService::wallet_import`] or `Wallet::decrypt_json`.
    pub fn wallet_export(&self, password: &str) -> Result<String, CoreError> {
        if password.is_empty() {
            return Err(CoreError::Wallet(
                "exportwallet password must not be empty".into(),
            ));
        }
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        w.encrypt_json(password)
    }

    /// v0.5.0 UX addition: export a checksummed `kostacon-wallet-backup`
    /// envelope around the unchanged v3 encrypted wallet. This is the
    /// RPC v3 `backup_export` format; `exportwallet` keeps returning the bare
    /// encrypted wallet so existing clients are unaffected.
    pub fn wallet_export_backup(&self, backup_password: &str) -> Result<String, CoreError> {
        if backup_password.is_empty() {
            return Err(CoreError::Wallet(
                "backup_export password must not be empty".into(),
            ));
        }
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        let file = kostacon_wallet_core::backup::build_backup(
            &w,
            "kostacond",
            backup_password,
            kostacon_wallet_core::unix_now(),
        )
        .map_err(|e| CoreError::Wallet(format!("backup_export: {e}")))?;
        serde_json::to_string_pretty(&file)
            .map_err(|e| CoreError::Wallet(format!("backup_export: {e}")))
    }

    /// v0.5.0 UX addition: verify, decrypt and install a checksummed backup
    /// produced by [`NodeService::wallet_export_backup`]. The backup passphrase
    /// is independent from the node's wallet-file password; the restored wallet
    /// is re-saved using the node's current persistence mode. A malformed,
    /// tampered or wrong-passphrase backup leaves the current wallet untouched.
    pub fn wallet_import_backup(
        &self,
        backup_document: &str,
        backup_password: &str,
    ) -> Result<WalletImportInfo, CoreError> {
        let (restored, info) =
            kostacon_wallet_core::backup::open_backup(backup_document, backup_password)
                .map_err(|e| CoreError::Wallet(format!("backup_import: {e}")))?;
        let result = WalletImportInfo {
            address_count: restored.next_index(),
            restore_height: restored.restore_height(),
            ring_size: restored.ring_size(),
            has_mnemonic: restored.has_mnemonic(),
        };
        if result.address_count == 0 {
            return Err(CoreError::Wallet(format!(
                "backup_import: backup '{}' contains no allocated address; restore it from its seed phrase and allocate an address first",
                info.wallet_name
            )));
        }
        let mut w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        *w = restored;
        self.save_wallet(&w)?;
        Ok(result)
    }

    /// Replace the embedded wallet with one restored from an encrypted backup
    /// produced by [`NodeService::wallet_export`]. The backup password is
    /// independent from the node's wallet-file password; the restored wallet is
    /// persisted using the node's current wallet persistence mode. Existing
    /// wallet files are overwritten only after successful decryption and
    /// validation of the backup, so keep an export of the old wallet first.
    pub fn wallet_import(
        &self,
        backup: &str,
        password: &str,
    ) -> Result<WalletImportInfo, CoreError> {
        let restored = Wallet::decrypt_json(backup, password)?;
        let info = WalletImportInfo {
            address_count: restored.next_index(),
            restore_height: restored.restore_height(),
            ring_size: restored.ring_size(),
            has_mnemonic: restored.has_mnemonic(),
        };
        let mut w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        *w = restored;
        self.save_wallet(&w)?;
        Ok(info)
    }

    /// Password-confirmed seed disclosure for `getseed`. The seed is a bearer
    /// secret: this method refuses to return it unless the caller proves
    /// knowledge of the wallet password (`password` must match the service's
    /// wallet password; constant-time comparison), or, for plaintext
    /// development wallets without a service password, passes the explicit
    /// `confirmation` phrase [`GETSEED_PLAINTEXT_CONFIRM`].
    pub fn wallet_reveal_seed(
        &self,
        password: Option<&str>,
        confirmation: Option<&str>,
    ) -> Result<SeedReveal, CoreError> {
        let service_pw = self
            .wallet_password
            .lock()
            .map_err(|_| CoreError::Wallet("wallet password mutex poisoned".into()))?
            .clone();
        match service_pw {
            Some(expected) => {
                let provided = password.unwrap_or("");
                if !constant_time_eq(provided.as_bytes(), expected.as_bytes()) {
                    return Err(CoreError::Wallet(
                        "getseed: wallet password confirmation failed".into(),
                    ));
                }
            }
            None => {
                // Plaintext development wallet: no stored password exists to
                // verify against, so require an explicit typed acknowledgement.
                if confirmation.map(|c| c.trim()) != Some(GETSEED_PLAINTEXT_CONFIRM) {
                    return Err(CoreError::Wallet(format!(
                        "getseed: wallet is stored in plaintext; pass confirmation phrase \"{GETSEED_PLAINTEXT_CONFIRM}\" (or encrypt the wallet with encryptwallet first)"
                    )));
                }
            }
        }
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        Ok(SeedReveal {
            seed_hex: w.seed_hex(),
            mnemonic: if w.has_mnemonic() {
                Some(w.mnemonic())
            } else {
                None
            },
            restore_height: w.restore_height(),
            encrypted_wallet: self.wallet_is_encrypted(),
        })
    }

    pub fn wallet_new_address(&self) -> Result<(u32, Address), CoreError> {
        let mut w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        let (idx, addr) = w.allocate_address();
        self.save_wallet(&w)?;
        Ok((idx, addr))
    }

    pub fn wallet_addresses(&self) -> Vec<(u32, Address)> {
        let Ok(w) = self.wallet.lock() else {
            return Vec::new();
        };
        (0..w.next_index()).map(|i| (i, w.address_at(i))).collect()
    }

    pub fn wallet_address_count(&self) -> usize {
        self.wallet
            .lock()
            .map(|w| w.next_index() as usize)
            .unwrap_or(0)
    }

    pub fn wallet_ring_size(&self) -> usize {
        self.wallet.lock().map(|w| w.ring_size()).unwrap_or(0)
    }

    /// Configure the ring size (8..=32; valid and persisted by the embedded
    /// wallet's `ring_size` field) used for new wallet transactions. The value
    /// lives in the loaded wallet and is written the next time that wallet is
    /// saved.
    pub fn wallet_set_ring_size(&self, ring_size: usize) -> Result<(), CoreError> {
        let mut w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        w.set_ring_size(ring_size)
    }

    pub fn wallet_default_address(&self) -> Result<Address, CoreError> {
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        w.latest_address().map(|(_, a)| a).ok_or_else(|| {
            CoreError::Wallet("wallet has no address; call getnewaddress first".into())
        })
    }

    pub fn wallet_scan(&self) -> Result<WalletScan, CoreError> {
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        let inner = self
            .inner
            .lock()
            .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
        let mut owned = Vec::new();
        // v0.3.0: a wallet restored with a birth height skips earlier blocks.
        let start = w.restore_height();
        for bh in &inner.active_chain {
            if let Some(block) = inner.blocks.get(bh) {
                if block.header.height < start {
                    continue;
                }
                w.scan_block(block, &inner.state.key_images, &mut owned);
            }
        }
        let next_height = inner.state.height + 1;
        let balance = w.balance_from_owned(&owned, next_height);
        Ok(WalletScan {
            owned,
            balance,
            next_height,
        })
    }

    pub fn wallet_balance(&self) -> Result<Balance, CoreError> {
        Ok(self.wallet_scan()?.balance)
    }

    pub fn wallet_owned_views(&self) -> Result<Vec<OwnedOutputView>, CoreError> {
        let scan = self.wallet_scan()?;
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        Ok(w.owned_views(&scan.owned))
    }

    pub fn wallet_build_transaction(
        &self,
        to: &Address,
        amount: u64,
        fee: Option<u64>,
    ) -> Result<Transaction, CoreError> {
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        let (blocks, state, next_height) = {
            let inner = self
                .inner
                .lock()
                .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
            let blocks: Vec<Block> = inner
                .active_chain
                .iter()
                .filter_map(|h| inner.blocks.get(h).cloned())
                .collect();
            (blocks, inner.state.clone(), inner.state.height + 1)
        };
        w.build_transaction(&blocks, &state, to, amount, fee, next_height)
    }

    // ------------------------------------------------------------------
    // Watch-only wallet (v0.6.0)
    // ------------------------------------------------------------------

    /// Create a view-key-only wallet from a hex view secret and an address
    /// string (main or subaddress). It can scan and report balance but can
    /// never sign or spend.
    pub fn create_watch_only_wallet(
        &self,
        view_key_hex: &str,
        address_str: &str,
    ) -> Result<(), CoreError> {
        let address = Address::decode(address_str.trim())
            .map_err(|e| CoreError::Wallet(format!("invalid address: {e}")))?;
        let wallet = WatchOnlyWallet::from_address(view_key_hex, address)?;
        let mut guard = self
            .watch_only
            .lock()
            .map_err(|_| CoreError::Wallet("watch-only mutex poisoned".into()))?;
        *guard = Some(WatchOnlyRuntime {
            wallet,
            outputs: Vec::new(),
        });
        Ok(())
    }

    /// Add another address sharing the watch-only wallet's view key.
    pub fn watch_only_add_address(&self, address_str: &str) -> Result<(), CoreError> {
        let address = Address::decode(address_str.trim())
            .map_err(|e| CoreError::Wallet(format!("invalid address: {e}")))?;
        let mut guard = self
            .watch_only
            .lock()
            .map_err(|_| CoreError::Wallet("watch-only mutex poisoned".into()))?;
        let rt = guard.as_mut().ok_or_else(|| {
            CoreError::Wallet("no watch-only wallet; call createwatchwallet first".into())
        })?;
        rt.wallet.add_address(address)
    }

    /// Add another address with its own view key (the built-in wallet derives
    /// an independent view key per address index, so subaddresses use this).
    pub fn watch_only_add_address_with_key(
        &self,
        view_key_hex: &str,
        address_str: &str,
    ) -> Result<(), CoreError> {
        let address = Address::decode(address_str.trim())
            .map_err(|e| CoreError::Wallet(format!("invalid address: {e}")))?;
        let mut guard = self
            .watch_only
            .lock()
            .map_err(|_| CoreError::Wallet("watch-only mutex poisoned".into()))?;
        let rt = guard.as_mut().ok_or_else(|| {
            CoreError::Wallet("no watch-only wallet; call createwatchwallet first".into())
        })?;
        rt.wallet.add_address_with_view_key(view_key_hex, address)
    }

    pub fn watch_only_exists(&self) -> bool {
        self.watch_only.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    /// Scan the active chain with the view key only. Range proofs are verified
    /// for each recognised output before it is reported.
    pub fn watch_only_scan(&self) -> Result<WatchOnlyScan, CoreError> {
        let blocks: Vec<Block> = {
            let inner = self
                .inner
                .lock()
                .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
            inner
                .active_chain
                .iter()
                .filter_map(|h| inner.blocks.get(h).cloned())
                .collect()
        };
        let next_height = self.height() + 1;
        let mut guard = self
            .watch_only
            .lock()
            .map_err(|_| CoreError::Wallet("watch-only mutex poisoned".into()))?;
        let rt = guard.as_mut().ok_or_else(|| {
            CoreError::Wallet("no watch-only wallet; call createwatchwallet first".into())
        })?;
        let outputs = rt.wallet.scan_blocks(&blocks);
        let balance = rt.wallet.balance_from_owned(&outputs, next_height);
        rt.outputs = outputs.clone();
        Ok(WatchOnlyScan {
            outputs,
            balance,
            next_height,
        })
    }

    pub fn watch_only_balance(&self) -> Result<Balance, CoreError> {
        Ok(self.watch_only_scan()?.balance)
    }

    /// A watch-only wallet can never create a spend transaction.
    pub fn watch_only_try_spend(
        &self,
        to: &Address,
        amount: u64,
    ) -> Result<Transaction, CoreError> {
        let guard = self
            .watch_only
            .lock()
            .map_err(|_| CoreError::Wallet("watch-only mutex poisoned".into()))?;
        let rt = guard.as_ref().ok_or_else(|| {
            CoreError::Wallet("no watch-only wallet; call createwatchwallet first".into())
        })?;
        rt.wallet.try_spend(to, amount)
    }

    // ------------------------------------------------------------------
    // Optional cover traffic (`cover_traffic` feature, default off)
    // ------------------------------------------------------------------

    /// True when this binary was compiled with the optional `cover_traffic`
    /// feature. Runtime activation still requires `--cover-traffic` /
    /// `cover_traffic = true` in the node config; the default is off.
    pub const fn cover_traffic_compiled() -> bool {
        cfg!(feature = "cover_traffic")
    }

    /// Configure the value moved by each cover-traffic self-transfer (atomic
    /// units). The default is [`COVER_TRAFFIC_AMOUNT`] (1 KST). A value of
    /// zero makes every tick skip. Larger values require a larger spendable
    /// reserve before a tick is emitted; the reserve itself never changes.
    pub fn set_cover_traffic_amount(&self, atomic: u64) {
        self.cover_tx_amount.store(atomic, Ordering::Relaxed);
    }

    /// Current cover-traffic self-transfer amount in atomic units.
    pub fn cover_traffic_amount(&self) -> u64 {
        self.cover_tx_amount.load(Ordering::Relaxed)
    }

    /// `(cover_tx_sent, cover_tx_skipped)` aggregate counters.
    pub fn cover_traffic_stats(&self) -> (u64, u64) {
        (
            self.cover_tx_sent.load(Ordering::Relaxed),
            self.cover_tx_skipped.load(Ordering::Relaxed),
        )
    }

    /// Emit one cover-traffic transaction.
    ///
    /// Design note (see `docs/THREAT_MODEL.md`): a CLSAG spend is unforgeable
    /// without a spend key of a real on-chain output, so a consensus-valid
    /// "dummy" transaction that spends nothing cannot exist. The cover
    /// transaction is therefore a **self-transfer**: it spends the embedded
    /// wallet's own mature outputs and pays the value back to the wallet's
    /// latest address, leaving the wallet except for the burned minimum fee.
    /// Value never goes to a third party and the wallet keeps
    /// [`COVER_TRAFFIC_RESERVE`] untouched. On the wire it is indistinguishable
    /// from a user payment: same version, CLSAG ring size, Bulletproofs,
    /// gamma-decoy ring and Dandelion++ propagation.
    ///
    /// Without the `cover_traffic` feature this always returns `Ok(None)` and
    /// increments the skipped counter. With the feature it returns `Ok(None)`
    /// (and counts a skip) when the node is halted, the wallet has no address,
    /// the spendable balance would fall below the reserve, or transaction
    /// construction fails (e.g. not enough mature decoys).
    pub fn emit_cover_traffic(&self) -> Result<Option<Hash32>, CoreError> {
        if self.finality_halt().is_some() {
            self.cover_tx_skipped.fetch_add(1, Ordering::Relaxed);
            return Ok(None);
        }
        #[cfg(not(feature = "cover_traffic"))]
        {
            self.cover_tx_skipped.fetch_add(1, Ordering::Relaxed);
            Ok(None)
        }
        #[cfg(feature = "cover_traffic")]
        {
            let fee = MIN_FEE;
            let scan = match self.wallet_scan() {
                Ok(s) => s,
                Err(_) => {
                    self.cover_tx_skipped.fetch_add(1, Ordering::Relaxed);
                    return Ok(None);
                }
            };
            let amount = self.cover_tx_amount.load(Ordering::Relaxed);
            if amount == 0 {
                self.cover_tx_skipped.fetch_add(1, Ordering::Relaxed);
                return Ok(None);
            }
            let minimum = COVER_TRAFFIC_RESERVE
                .saturating_add(fee)
                .saturating_add(amount);
            if scan.balance.available < minimum {
                self.cover_tx_skipped.fetch_add(1, Ordering::Relaxed);
                return Ok(None);
            }
            let Ok(to) = self.wallet_default_address() else {
                self.cover_tx_skipped.fetch_add(1, Ordering::Relaxed);
                return Ok(None);
            };
            let tx = match self.wallet_build_transaction(&to, amount, Some(fee)) {
                Ok(tx) => tx,
                Err(_) => {
                    self.cover_tx_skipped.fetch_add(1, Ordering::Relaxed);
                    return Ok(None);
                }
            };
            let txid = self.submit_transaction(tx, true)?;
            let sent = self.cover_tx_sent.fetch_add(1, Ordering::Relaxed) + 1;
            // Aggregate-only log: no txid, no amount, no addresses.
            eprintln!("[privacy] cover traffic self-transfer emitted (aggregate count={sent})");
            Ok(Some(txid))
        }
    }

    /// Start the background cover-traffic emitter (only compiled with
    /// `cover_traffic`). Every `interval` the thread tries one self-transfer
    /// through [`NodeService::emit_cover_traffic`]; skips are silent apart from
    /// the aggregate metric. Holds a `Weak` reference so the thread exits when
    /// the service is dropped. Off unless the operator opts in.
    #[cfg(feature = "cover_traffic")]
    pub fn start_cover_traffic(
        self: &Arc<Self>,
        interval: std::time::Duration,
    ) -> std::thread::JoinHandle<()> {
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || loop {
            std::thread::sleep(interval);
            let Some(service) = weak.upgrade() else {
                break;
            };
            let _ = service.emit_cover_traffic();
        })
    }

    // ------------------------------------------------------------------
    // View-key scanning for external wallets
    // ------------------------------------------------------------------

    pub fn scan_outputs(
        &self,
        view_key_hex: &str,
        spend_key_hex: Option<&str>,
        address_str: Option<&str>,
        from_height: u64,
    ) -> Result<Vec<ScanOutput>, CoreError> {
        let view = kostacon_crypto::keys::decode_secret(view_key_hex)
            .map_err(|e| CoreError::Wallet(format!("invalid view key: {e}")))?;
        let spend = match spend_key_hex {
            Some(s) => Some(
                kostacon_crypto::keys::decode_secret(s)
                    .map_err(|e| CoreError::Wallet(format!("invalid spend key: {e}")))?,
            ),
            None => None,
        };
        let address = match address_str {
            Some(s) => {
                let addr = Address::decode(s)
                    .map_err(|e| CoreError::Wallet(format!("invalid address: {e}")))?;
                // Both main and subaddresses use the master view secret `a`
                // with the base ECDH key (A for main, carried base A for sub).
                let expected_view_pub = addr.ecdh_view_pub();
                if compress_point(&(view * generator_g())) != *expected_view_pub {
                    return Err(CoreError::Wallet(
                        "view key does not correspond to the supplied address".into(),
                    ));
                }
                // Main: spend secret b with bG = B. Subaddress: subaddress
                // spend secret d = b + m with dG = D = spend_pub.
                if let Some(b) = &spend {
                    if compress_point(&(b * generator_g())) != addr.spend_pub {
                        return Err(CoreError::Wallet(
                            "spend key does not correspond to the supplied address".into(),
                        ));
                    }
                }
                addr
            }
            None => {
                let Some(b) = &spend else {
                    return Err(CoreError::Wallet(
                        "scanoutputs requires either an address (view-only scan) or a spend key"
                            .into(),
                    ));
                };
                Address::from_secret(&view, b)
            }
        };
        let inner = self
            .inner
            .lock()
            .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
        let mut out = Vec::new();
        for bh in &inner.active_chain {
            let Some(block) = inner.blocks.get(bh) else {
                continue;
            };
            if block.header.height < from_height {
                continue;
            }
            for tx in &block.transactions {
                let txid = tx.txid();
                for (i, o) in tx.outputs.iter().enumerate() {
                    let idx = i as u32;
                    let spent;
                    let key_image;
                    let amount;
                    let blinding;
                    if let Some(b) = &spend {
                        let Ok(Some(rec)) = recover_output_with_spend(
                            &view,
                            b,
                            &address,
                            &tx.tx_pub_key,
                            idx,
                            &o.stealth_pub,
                            &o.enc_amount,
                            &o.commitment,
                        ) else {
                            continue;
                        };
                        let Some(sk) = rec.spend_key else {
                            continue;
                        };
                        let Ok(ki) = compute_key_image(&sk, &o.stealth_pub) else {
                            continue;
                        };
                        spent = Some(inner.state.key_images.contains(&ki));
                        key_image = Some(hex_encode(&ki));
                        amount = rec.amount;
                        blinding = rec.blinding;
                    } else {
                        let Ok(Some(rec)) = recover_output_view(
                            &view,
                            &address,
                            &tx.tx_pub_key,
                            idx,
                            &o.stealth_pub,
                            &o.enc_amount,
                            &o.commitment,
                        ) else {
                            continue;
                        };
                        spent = None;
                        key_image = None;
                        amount = rec.amount;
                        blinding = rec.blinding;
                    }
                    out.push(ScanOutput {
                        txid: hex_encode(&txid),
                        output_index: idx,
                        height: block.header.height,
                        coinbase: tx.is_coinbase(),
                        amount,
                        commitment: hex_encode(o.commitment.as_bytes()),
                        blinding: hex_encode(&kostacon_crypto::hash::scalar_to_bytes(&blinding)),
                        stealth_pub: hex_encode(&o.stealth_pub),
                        spent,
                        key_image,
                    });
                }
            }
        }
        Ok(out)
    }

    /// Generate a deterministic dev genesis block. Used by the genesis example
    /// and tests; production networks should distribute a fixed genesis file.
    pub fn dev_genesis(founder: &Address) -> Result<Block, CoreError> {
        let engine = Sha256Pow;
        let tx = build_coinbase(0, founder, block_subsidy(0))?;
        let mut header = Block::header_with_root(
            0,
            [0u8; 32],
            GENESIS_TIMESTAMP,
            engine.initial_difficulty_bits(),
            vec![tx.clone()],
        );
        header.version = BLOCK_VERSION;
        engine.mine(&mut header)?;
        let block = Block {
            header,
            transactions: vec![tx],
        };
        validate_genesis(&block, &engine)?;
        Ok(block)
    }

    // ------------------------------------------------------------------
    // P2P message handling
    // ------------------------------------------------------------------

    /// Headers-first step 1: validate a batch of headers, then request bodies
    /// for unknown blocks (batched `GetBlocks` when the batch extends our tip,
    /// per-hash `GetBlock` for side branches). Bodies are never requested for
    /// headers that fail continuity, PoW or expected-difficulty checks.
    fn handle_headers(&self, headers: Vec<BlockHeader>) -> Vec<Message> {
        self.headers_received.fetch_add(1, Ordering::Relaxed);
        if headers.is_empty() {
            return Vec::new();
        }
        let now = unix_now();
        let inner = match self.inner.lock() {
            Ok(i) => i,
            Err(_) => return Vec::new(),
        };
        let first = &headers[0];
        if first.height == 0 || !inner.blocks.contains_key(&first.prev_hash) {
            // We do not know the fork point yet: fetch the parent block body.
            return vec![Message::GetBlock {
                hash: first.prev_hash,
            }];
        }
        let mut chain_headers = match headers_for_chain(&inner, first.prev_hash) {
            Ok(h) => h,
            Err(_) => return Vec::new(),
        };
        let mut unknown: Vec<Hash32> = Vec::new();
        let mut validated = 0usize;
        let mut last_hash = first.prev_hash;
        for (i, h) in headers.iter().take(MAX_HEADER_BATCH).enumerate() {
            let expected_height = match first.height.checked_add(i as u64) {
                Some(v) => v,
                None => break,
            };
            if h.height != expected_height || h.version != BLOCK_VERSION {
                eprintln!("[headers] dropping batch at header {i}: bad height/version");
                break;
            }
            if h.prev_hash != last_hash {
                eprintln!(
                    "[headers] dropping batch at height {}: broken prev_hash link",
                    h.height
                );
                break;
            }
            let parent_ts = chain_headers.last().map(|p| p.timestamp).unwrap_or(0);
            if h.timestamp < parent_ts || h.timestamp > now.saturating_add(MAX_FUTURE_DRIFT_SECS) {
                eprintln!(
                    "[headers] rejecting header at height {}: bad timestamp",
                    h.height
                );
                break;
            }
            let expected_bits = self.engine.expected_difficulty_bits(&chain_headers);
            if h.difficulty_bits != expected_bits {
                eprintln!(
                    "[headers] rejecting header at height {}: difficulty {} != expected {expected_bits}",
                    h.height, h.difficulty_bits
                );
                break;
            }
            if !self.engine.verify_pow(h) {
                eprintln!(
                    "[headers] rejecting header at height {}: insufficient proof of work",
                    h.height
                );
                break;
            }
            let hash = header_hash(h);
            last_hash = hash;
            chain_headers.push(h.clone());
            validated += 1;
            if !inner.blocks.contains_key(&hash) {
                unknown.push(hash);
            }
        }
        self.headers_validated
            .fetch_add(validated as u64, Ordering::Relaxed);
        if validated == 0 {
            return Vec::new();
        }
        // Only when the entire validated prefix extends our active tip can we
        // request the bodies as a contiguous range.
        if first.prev_hash == inner.state.tip_hash {
            if unknown.is_empty() {
                // Headers are already known; nothing to fetch.
                return Vec::new();
            }
            let from_height = first.height;
            return vec![Message::GetBlocks {
                from_height,
                limit: (validated as u32).min(MAX_HEADER_BATCH as u32),
            }];
        }
        unknown
            .into_iter()
            .take(MAX_SIDE_BRANCH_FETCH)
            .map(|hash| Message::GetBlock { hash })
            .collect()
    }

    fn relay_fluff(&self, except: Option<u64>, tx: Transaction, net: &Network) {
        net.broadcast_except(except, &Message::FluffTx { tx });
        net.note_fluff_broadcast();
        self.fluff_relayed.fetch_add(1, Ordering::Relaxed);
    }

    fn handle_stem(&self, peer_id: u64, tx: Transaction, hops: u8) -> Vec<Message> {
        self.stem_received.fetch_add(1, Ordering::Relaxed);
        // Validate and add locally without normal gossip.
        if self.submit_transaction(tx.clone(), false).is_err() {
            return Vec::new();
        }
        let Some(net) = self.network() else {
            // No live network (direct handler call): report fluff to the
            // caller so the transaction is not silently dropped.
            return vec![Message::FluffTx { tx }];
        };
        let stem_hops = net.dandelion_config().stem_hops;
        // Dandelion++ v0.3.0: per-hop fluff probability p_fluff (default 0.1)
        // and forward only to a peer from the current epoch's stem set.
        if hops >= stem_hops || net.should_fluff_at_hop() {
            self.relay_fluff(Some(peer_id), tx, &net);
            return Vec::new();
        }
        match net.pick_stem_forward(&tx.txid(), Some(peer_id)) {
            Some(next) => {
                if net.send_to(
                    next,
                    &Message::StemTx {
                        tx: tx.clone(),
                        hops: hops.saturating_add(1),
                    },
                ) {
                    net.note_stem_forwarded();
                    self.stem_forwarded.fetch_add(1, Ordering::Relaxed);
                } else {
                    self.relay_fluff(Some(peer_id), tx, &net);
                }
            }
            None => self.relay_fluff(Some(peer_id), tx, &net),
        }
        Vec::new()
    }

    fn handle_fluff(&self, peer_id: u64, tx: Transaction) -> Vec<Message> {
        self.fluff_received.fetch_add(1, Ordering::Relaxed);
        let txid = tx.txid();
        let first_time = match self.fluff_seen.lock() {
            Ok(mut seen) => {
                if seen.len() > 100_000 {
                    seen.clear();
                }
                seen.insert(txid)
            }
            Err(_) => false,
        };
        if !first_time {
            return Vec::new();
        }
        // Accept into our mempool if new; duplicates are fine (we relay the
        // fluff once regardless, which is what diffuses it across the network).
        let _ = self.submit_transaction(tx.clone(), false);
        if let Some(net) = self.network() {
            self.relay_fluff(Some(peer_id), tx, &net);
        }
        Vec::new()
    }
}

// ----------------------------------------------------------------------
// Tree helpers
// ----------------------------------------------------------------------

fn chain_hashes(inner: &NodeInner, tip: Hash32) -> Result<Vec<Hash32>, CoreError> {
    let mut rev = Vec::new();
    let mut cur = tip;
    loop {
        let block = inner
            .blocks
            .get(&cur)
            .ok_or_else(|| CoreError::Storage("missing block in parent walk".into()))?;
        rev.push(cur);
        if block.header.height == 0 {
            break;
        }
        cur = block.header.prev_hash;
        if rev.len() > inner.blocks.len() + 1 {
            return Err(CoreError::Storage("cycle in block parent links".into()));
        }
    }
    rev.reverse();
    Ok(rev)
}

fn headers_for_chain(inner: &NodeInner, tip: Hash32) -> Result<Vec<BlockHeader>, CoreError> {
    let hashes = chain_hashes(inner, tip)?;
    let mut out = Vec::with_capacity(hashes.len());
    for h in hashes {
        let b = inner
            .blocks
            .get(&h)
            .ok_or_else(|| CoreError::Storage("missing block while collecting headers".into()))?;
        out.push(b.header.clone());
    }
    Ok(out)
}

fn blocks_for_chain(inner: &NodeInner, tip: Hash32) -> Result<Vec<Block>, CoreError> {
    let hashes = chain_hashes(inner, tip)?;
    let mut out = Vec::with_capacity(hashes.len());
    for h in hashes {
        let b = inner
            .blocks
            .get(&h)
            .ok_or_else(|| CoreError::Storage("missing block while collecting chain".into()))?;
        out.push(b.clone());
    }
    Ok(out)
}

fn best_tip(inner: &NodeInner) -> Option<Hash32> {
    let mut best: Option<(Hash32, u128)> = None;
    for h in &inner.tips {
        let w = *inner.work.get(h).unwrap_or(&0);
        match best {
            None => best = Some((*h, w)),
            Some((bh, bw)) => {
                if w > bw || (w == bw && *h < bh) {
                    best = Some((*h, w));
                }
            }
        }
    }
    best.map(|(h, _)| h)
}

// ----------------------------------------------------------------------
// P2P callbacks
// ----------------------------------------------------------------------

impl NodeApi for NodeService {
    fn local_version(&self) -> VersionMessage {
        let (height, tip) = {
            let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            (inner.state.height, inner.state.tip_hash)
        };
        let listen_addr = self
            .listen_addr
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        VersionMessage {
            protocol: kostacon_core::params::P2P_PROTOCOL_VERSION,
            chain_id: self.chain_id,
            height,
            tip,
            listen_addr: if listen_addr.is_empty() {
                None
            } else {
                Some(listen_addr)
            },
            agent: AGENT.to_string(),
        }
    }

    fn on_peer_connected(&self, remote: &VersionMessage) -> Vec<Message> {
        let local = self.local_version();
        let mut requests = Vec::new();
        if remote.height > local.height {
            // Headers-first sync: ask for headers before any bodies.
            requests.push(Message::GetHeaders {
                from_height: local.height + 1,
                limit: SYNC_BATCH,
            });
        } else if remote.tip != local.tip {
            // Same or lower height with a different tip: inspect headers around
            // our tip height to locate the fork point, then fetch bodies.
            let lookback = SYNC_BATCH as u64;
            requests.push(Message::GetHeaders {
                from_height: local.height.saturating_sub(lookback),
                limit: lookback as u32 + SYNC_BATCH,
            });
        }
        requests.push(Message::GetPeers);
        requests
    }

    fn on_message(&self, message: Message) -> Vec<Message> {
        self.on_peer_message(0, message)
    }

    fn on_peer_message(&self, peer_id: u64, message: Message) -> Vec<Message> {
        match message {
            Message::Version(_) => Vec::new(),
            Message::GetHeaders { from_height, limit } => {
                let headers = self.get_headers_from_height(from_height, limit);
                vec![Message::Headers { headers }]
            }
            Message::Headers { headers } => self.handle_headers(headers),
            Message::GetBlocks { from_height, limit } => {
                let blocks = self.get_blocks_from_height(from_height, limit);
                vec![Message::Blocks { blocks }]
            }
            Message::Blocks { blocks } => {
                let height_before = self.height();
                let batch_len = blocks.len();
                let mut replies = Vec::new();
                let mut stopped_early = false;
                for block in blocks {
                    let orphan_replies = self.import_from_peer(block);
                    if !orphan_replies.is_empty() {
                        // A fork: stop consuming the batch and fetch the missing
                        // parent by hash first.
                        replies.extend(orphan_replies);
                        stopped_early = true;
                        break;
                    }
                }
                if !stopped_early
                    && replies.is_empty()
                    && batch_len == SYNC_BATCH as usize
                    && self.height() > height_before
                {
                    // Full batch made progress: ask for the next header chunk.
                    replies.push(Message::GetHeaders {
                        from_height: self.height() + 1,
                        limit: SYNC_BATCH,
                    });
                }
                replies
            }
            Message::GetBlock { hash } => match self.get_block_by_hash(&hash) {
                Some(block) => vec![Message::Block { block }],
                None => Vec::new(),
            },
            Message::Block { block } | Message::NewBlock { block } => {
                // If this body fills in a block at or below our current height
                // (for example the parent of a side-branch fork that was
                // fetched after a header batch did not connect at the same
                // height), the active tip may have switched to that branch.
                // Resume headers-first sync from the new tip; without this the
                // node can remain parked at the fork's height.
                let side_or_same_height = block.header.height <= self.height();
                let replies = self.import_from_peer(block);
                if replies.is_empty() && side_or_same_height {
                    vec![Message::GetHeaders {
                        from_height: self.height() + 1,
                        limit: SYNC_BATCH,
                    }]
                } else {
                    replies
                }
            }
            Message::GetTxProof { txid } => {
                // SPV proof service (v0.3.0). Unknown txids and mempool-only
                // transactions both answer `TxProof { proof: None }`.
                vec![Message::TxProof {
                    proof: self.transaction_proof(&txid),
                }]
            }
            Message::TxProof { .. } => Vec::new(),
            Message::StemTx { tx, hops } => self.handle_stem(peer_id, tx, hops),
            Message::FluffTx { tx } | Message::NewTx { tx } => self.handle_fluff(peer_id, tx),
            Message::GetPeers => {
                self.peers_gossiped.fetch_add(1, Ordering::Relaxed);
                let addrs: Vec<String> = self
                    .peers_info()
                    .into_iter()
                    .filter_map(|p| p.listen_addr)
                    .filter(|a| !a.is_empty() && a != "0.0.0.0:0" && !a.starts_with("0.0.0.0"))
                    .collect();
                vec![Message::Peers { addrs }]
            }
            Message::Peers { addrs } => {
                if let Some(net) = self.network() {
                    let added = net.add_peer_candidates(addrs);
                    self.peer_addrs_learned
                        .fetch_add(added as u64, Ordering::Relaxed);
                }
                Vec::new()
            }
            Message::Ping { nonce } => vec![Message::Pong { nonce }],
            Message::Pong { .. } => Vec::new(),
        }
    }

    fn on_peer_disconnected(&self) {
        // Persist peer reputation across restarts (schema v4 peer_scores).
        self.persist_peer_scores();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kostacon_core::params::{FINALITY_DEPTH, INITIAL_DIFFICULTY_BITS};
    use std::path::Path;

    /// Test engine: accepts any PoW (nonce ignored) with a fixed difficulty so
    /// fork-choice/finality logic can be exercised without hashing cost.
    struct FixedBitsEngine;
    impl ConsensusEngine for FixedBitsEngine {
        fn name(&self) -> &'static str {
            "test-fixed-bits"
        }
        fn initial_difficulty_bits(&self) -> u32 {
            INITIAL_DIFFICULTY_BITS
        }
        fn expected_difficulty_bits(&self, _parent_chain: &[BlockHeader]) -> u32 {
            INITIAL_DIFFICULTY_BITS
        }
        fn block_work(&self, difficulty_bits: u32) -> u128 {
            1u128 << difficulty_bits.min(127)
        }
        fn verify_pow(&self, _header: &BlockHeader) -> bool {
            true
        }
        fn mine(&self, header: &mut BlockHeader) -> Result<(), CoreError> {
            header.nonce = header.nonce.wrapping_add(1);
            Ok(())
        }
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "kostacon_service_{tag}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn fixed_node(dir: &Path) -> Arc<NodeService> {
        let storage =
            Arc::new(kostacon_storage::SqliteStorage::open(dir.join("chain.sqlite")).unwrap());
        let engine: Arc<dyn ConsensusEngine> = Arc::new(FixedBitsEngine);
        NodeService::open(
            storage,
            engine,
            kostacon_node_genesis(),
            dir.to_path_buf(),
            dir.join("wallet.json"),
            "127.0.0.1:0".into(),
        )
        .unwrap()
    }

    fn kostacon_node_genesis() -> Block {
        crate::genesis::genesis_block()
    }

    #[test]
    fn deep_reorg_halts_and_shallow_reorg_succeeds() {
        let dir_a = tmp_dir("deep_a");
        let dir_b = tmp_dir("deep_b");
        let a = fixed_node(&dir_a);
        let b = fixed_node(&dir_b);
        let addr = Address::from_secret(
            &kostacon_crypto::hash::random_scalar(),
            &kostacon_crypto::hash::random_scalar(),
        );
        // Fork B must exceed FINALITY_DEPTH so its reorg attempt is deeper than allowed.
        // A's chain is FINALITY_DEPTH + 1 blocks and B's is two blocks longer. If B
        // wins the equal-work tie-break at A's height the reorg depth is already
        // FINALITY_DEPTH + 1; otherwise B only becomes the best tip one block later
        // and the depth is still FINALITY_DEPTH + 1. Either way the guard must fire.
        let depth = FINALITY_DEPTH as usize + 1;
        let a_blocks = a.mine_blocks(&addr, depth as u64).unwrap();
        // Make sure B's first block gets a different timestamp/hash from A's, so
        // the two branches diverge at genesis instead of being the same chain.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let b_blocks = b.mine_blocks(&addr, depth as u64 + 2).unwrap();
        assert_eq!(a.height(), depth as u64);
        assert_ne!(a_blocks[0], b_blocks[0]);
        // Feed B's blocks (skip genesis) into A.
        let mut saw_finality_error = false;
        for h in 1..=b_blocks.len() {
            let blk = b.get_block_by_height(h as u64).unwrap();
            match a.import_block(blk) {
                Ok(_) => {}
                Err(e) => {
                    let msg = e.to_string();
                    assert!(msg.contains("finality"), "unexpected error: {msg}");
                    saw_finality_error = true;
                    break;
                }
            }
        }
        assert!(saw_finality_error, "deep reorg must be rejected");
        assert!(a.finality_halt().is_some());
        // The HTTP health/metrics surface reports the halt so operators and
        // orchestrators notice it (GET /health -> 503, metrics gauge 1).
        {
            use kostacon_rpc::RpcBackend;
            let backend = crate::rpc_backend::NodeRpcBackend::new(a.clone());
            let (healthy, body) = backend.health();
            assert!(!healthy, "halted service must be unhealthy: {body}");
            assert_eq!(body["status"], "halted", "{body}");
            assert_eq!(body["healthy"], false, "{body}");
            assert!(body["finality_halt"].as_str().is_some(), "{body}");
            assert!(backend.metrics().contains("kostacon_finality_halted 1"));
            assert_eq!(
                backend.call("gethealth", serde_json::json!([])).unwrap()["status"],
                "halted"
            );
            // Mempool submission and mining are refused while halted.
            assert!(a.mine_one(&addr).is_err());
        }
        assert_eq!(a.height(), depth as u64, "active chain must not change");
        assert_eq!(a.tip_hash(), a_blocks.last().copied().unwrap());
        // Further imports stay rejected while halted.
        let extra = b.get_block_by_height(b_blocks.len() as u64).unwrap();
        let err = a.import_block(extra).unwrap_err().to_string();
        assert!(err.contains("halted"), "unexpected error: {err}");
        drop((a, b));
        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);

        // Shallow reorg (well within FINALITY_DEPTH) must succeed.
        let dir_c = tmp_dir("shallow_c");
        let dir_d = tmp_dir("shallow_d");
        let c = fixed_node(&dir_c);
        let d = fixed_node(&dir_d);
        c.mine_blocks(&addr, 3).unwrap();
        d.mine_blocks(&addr, 5).unwrap();
        for h in 1..=5u64 {
            let blk = d.get_block_by_height(h).unwrap();
            // Ignore errors for intermediate tie-break states; final must be active.
            let _ = c.import_block(blk);
        }
        assert!(c.finality_halt().is_none());
        assert_eq!(c.height(), 5);
        assert_eq!(c.tip_hash(), d.tip_hash());
        drop((c, d));
        let _ = std::fs::remove_dir_all(&dir_c);
        let _ = std::fs::remove_dir_all(&dir_d);
    }

    /// INV-FINALITY-HALT persistence: a deep-reorg halt is stored in SQLite,
    /// restored by a fresh `NodeService::open`, keeps health/ready not-ready
    /// and continues rejecting blocks until the explicit RPC confirmation.
    #[test]
    fn finality_halt_survives_restart_and_needs_confirmed_reset() {
        use kostacon_rpc::RpcBackend;
        use serde_json::json;

        let dir_a = tmp_dir("halt_restart_a");
        let dir_b = tmp_dir("halt_restart_b");
        let a = fixed_node(&dir_a);
        let b = fixed_node(&dir_b);
        let addr = Address::from_secret(
            &kostacon_crypto::hash::random_scalar(),
            &kostacon_crypto::hash::random_scalar(),
        );
        let depth = FINALITY_DEPTH as usize + 1;
        let _ = a.mine_blocks(&addr, depth as u64).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let b_blocks = b.mine_blocks(&addr, depth as u64 + 2).unwrap();
        let mut halted = false;
        for h in 1..=b_blocks.len() {
            match a.import_block(b.get_block_by_height(h as u64).unwrap()) {
                Ok(_) => {}
                Err(e) => {
                    assert!(e.to_string().contains("finality"), "{e}");
                    halted = true;
                    break;
                }
            }
        }
        assert!(halted, "deep fork must halt the node");
        assert!(a.finality_halt().is_some());
        drop(b);
        drop(a);

        // A fresh process/service sees the persisted halt and cannot mine or
        // import its way out of it.
        let restarted = fixed_node(&dir_a);
        let reason = restarted
            .finality_halt()
            .expect("halt must be restored from SQLite after restart");
        assert!(reason.contains("exceeds FINALITY_DEPTH"), "{reason}");
        let record = restarted
            .finality_halt_record()
            .expect("persisted halt record");
        assert!(record.detected_at > 0);
        let backend = crate::rpc_backend::NodeRpcBackend::new(restarted.clone());
        let (healthy, body) = backend.health();
        assert!(!healthy, "halted node must fail liveness: {body}");
        assert_eq!(body["finality_halt"], json!(reason));
        let (ready, ready_body) = backend.ready();
        assert!(!ready, "halted node must fail readiness: {ready_body}");
        let metrics = backend.metrics();
        assert!(metrics.contains("kostacon_finality_halted 1"), "{metrics}");
        let status = backend
            .call("getfinalityhalt", serde_json::json!([]))
            .unwrap();
        assert_eq!(status["halted"], true);
        assert_eq!(status["finality_halt"], json!(reason));
        assert!(status["record"]["detected_at"].is_u64());
        let before = restarted.height();
        assert!(restarted.mine_one(&addr).is_err());
        let extra = restarted.get_block_by_height(before).unwrap();
        assert!(restarted.import_block(extra).is_err());
        assert_eq!(restarted.height(), before);

        // resetfinalityhalt requires the exact phrase; wrong input is safer
        // than a partial reset and leaves the persisted flag intact.
        let err = backend
            .call("resetfinalityhalt", json!(["WRONG"]))
            .unwrap_err();
        assert!(err.message.contains("RESET_FINALITY_HALT"), "{err:?}");
        assert!(restarted.finality_halt().is_some());
        let reset = backend
            .call("resetfinalityhalt", json!([FINALITY_HALT_RESET_PHRASE]))
            .unwrap();
        assert_eq!(reset["reset"], true);
        assert_eq!(reset["was_halted"], true);
        assert!(restarted.finality_halt().is_none());
        let cleared = backend
            .call("getfinalityhalt", serde_json::json!([]))
            .unwrap();
        assert_eq!(cleared["halted"], false);
        assert!(cleared["record"].is_null());
        // With the halt cleared and no new invalid block, the node reports
        // healthy and ready again.
        assert!(backend.health().0);
        assert!(backend.ready().0);
        drop(backend);
        assert!(restarted.finality_halt_record().is_none());
        drop(restarted);

        // The cleared flag also stays cleared across another restart.
        let again = fixed_node(&dir_a);
        assert!(
            again.finality_halt().is_none(),
            "confirmed reset must persist across restart"
        );
        drop(again);
        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn rejected_transaction_counter_is_exposed_in_metrics() {
        use kostacon_rpc::RpcBackend;

        let dir = tmp_dir("tx_rejected_metric");
        let node = fixed_node(&dir);
        assert_eq!(node.tx_rejected_count(), 0);
        let invalid = Transaction {
            version: 3,
            coinbase_height: None,
            fee_tier: 0,
            inputs: Vec::new(),
            outputs: Vec::new(),
            fee_commitment: None,
            fee_range_proof: None,
            tx_pub_key: [0u8; 32],
            coinbase_proof: None,
        };
        assert!(node.submit_transaction(invalid, false).is_err());
        assert_eq!(node.tx_rejected_count(), 1);
        let backend = crate::rpc_backend::NodeRpcBackend::new(node.clone());
        let metrics = backend.metrics();
        assert!(
            metrics.contains("kostacon_transactions_rejected_total 1"),
            "{metrics}"
        );
        assert!(metrics.contains("kostacon_block_time_seconds"));
        drop(node);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
