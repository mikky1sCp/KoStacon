//! Node service: chain tree + fork choice + mempool + wallet + mining + P2P callbacks.
//!
//! ## Chain selection
//! Every valid block is kept in memory and in storage, including side branches.
//! Cumulative work is `sum(2^difficulty_bits)`. The active chain is the tip with
//! the greatest work; ties are broken by the lexicographically smaller block
//! hash. Reorganizations rebuild the derived state (`ChainState`) from genesis
//! and revalidate/re-add non-conflicting transactions to the mempool.
//!
//! ## Privacy
//! The service never decrypts transaction amounts for validation. Range proofs,
//! ring signatures, key images and commitment balance are checked in
//! `kostacon_core::validation`. Wallet decryption happens only inside wallet
//! methods for outputs owned by the supplied/embedded wallet keys.

use kostacon_core::builder::build_coinbase;
use kostacon_core::consensus::{ConsensusEngine, Sha256Pow};
use kostacon_core::error::CoreError;
use kostacon_core::mempool::Mempool;
use kostacon_core::params::{
    block_subsidy, BLOCK_VERSION, GENESIS_TIMESTAMP,
};
use kostacon_core::storage::Storage;
use kostacon_core::types::{Block, BlockHeader, ChainState, Hash32, Transaction};
use kostacon_core::validation::{validate_block, validate_genesis};
use kostacon_crypto::hash::{compress_point, generator_g, hex_encode};
use kostacon_crypto::ring::compute_key_image;
use kostacon_crypto::stealth::{recover_output_view, recover_output_with_spend};
use kostacon_crypto::Address;
use kostacon_net::network::{PeerInfo, NodeApi};
use kostacon_net::protocol::{Message, VersionMessage};
use kostacon_net::Network;
use kostacon_wallet::{Balance, OwnedOutput, OwnedOutputView, Wallet, WALLET_PLAINTEXT_WARNING};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

pub const AGENT: &str = "kostacond/0.1.0";
pub const SYNC_BATCH: u32 = 64;

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportOutcome {
    Added { hash: Hash32, active_chain_changed: bool },
    Known,
    Orphan { missing_parent: Hash32 },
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

/// Result of scanning one wallet key pair against the active chain.
#[derive(Clone, Debug)]
pub struct WalletScan {
    pub owned: Vec<OwnedOutput>,
    pub balance: Balance,
    pub next_height: u64,
}

pub struct NodeService {
    pub chain_id: Hash32,
    pub data_dir: PathBuf,
    pub wallet_path: PathBuf,
    engine: Arc<dyn ConsensusEngine>,
    storage: Arc<dyn Storage>,
    inner: Mutex<NodeInner>,
    wallet: Mutex<Wallet>,
    network: Mutex<Option<Weak<Network>>>,
    listen_addr: Mutex<String>,
}

impl NodeService {
    /// Open or initialize a node. If storage is empty, `genesis` is validated,
    /// saved and made the active chain. If storage is non-empty, the genesis hash
    /// must match the stored chain id.
    pub fn open(
        storage: Arc<dyn Storage>,
        engine: Arc<dyn ConsensusEngine>,
        genesis: Block,
        data_dir: PathBuf,
        wallet_path: PathBuf,
        listen_addr: String,
    ) -> Result<Arc<Self>, CoreError> {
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
            let tip = storage
                .load_tip_hash()?
                .ok_or_else(|| CoreError::Storage("database has blocks but no active tip".into()))?;
            Self::load_inner(all_blocks, genesis_hash, tip, &*engine)?
        };

        let wallet = if wallet_path.exists() {
            Wallet::load(&wallet_path)?
        } else {
            let w = Wallet::new_random();
            w.save(&wallet_path)?;
            eprintln!("[wallet] {WALLET_PLAINTEXT_WARNING}");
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
            network: Mutex::new(None),
            listen_addr: Mutex::new(listen_addr),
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
            return Err(CoreError::Storage("genesis block missing from database".into()));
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
        work.insert(genesis_hash, engine.block_work(genesis.header.difficulty_bits));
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
                    work.insert(child, pw.saturating_add(engine.block_work(cb.header.difficulty_bits)));
                    queue.push_back(child);
                }
            }
        }
        if !blocks.contains_key(&committed_tip) {
            return Err(CoreError::Storage("stored tip is not connected to genesis".into()));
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
                return Err(CoreError::Storage("cycle in stored block parent links".into()));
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
        })
    }

    pub fn set_network(&self, network: &Arc<Network>) {
        if let Ok(mut g) = self.network.lock() {
            *g = Some(Arc::downgrade(network));
        }
    }

    pub fn set_listen_addr(&self, addr: &str) {
        if let Ok(mut g) = self.listen_addr.lock() {
            *g = addr.to_string();
        }
    }

    fn network(&self) -> Option<Arc<Network>> {
        self.network.lock().ok().and_then(|g| g.as_ref().and_then(|w| w.upgrade()))
    }

    pub fn broadcast(&self, msg: &Message) {
        if let Some(net) = self.network() {
            net.broadcast(msg);
        }
    }

    pub fn engine_name(&self) -> String {
        self.engine.name().to_string()
    }

    pub fn height(&self) -> u64 {
        self.inner.lock().map(|i| i.state.height).unwrap_or(0)
    }

    pub fn tip_hash(&self) -> Hash32 {
        self.inner.lock().map(|i| i.state.tip_hash).unwrap_or([0u8; 32])
    }

    pub fn block_count(&self) -> u64 {
        self.height().saturating_add(1)
    }

    pub fn mempool_len(&self) -> usize {
        self.inner.lock().map(|i| i.mempool.len()).unwrap_or(0)
    }

    /// Transaction ids currently waiting in the mempool, in inclusion order.
    pub fn mempool_txids(&self) -> Vec<Hash32> {
        self.inner
            .lock()
            .map(|i| i.mempool.ordered_txids().to_vec())
            .unwrap_or_default()
    }

    pub fn peer_count(&self) -> usize {
        self.network().map(|n| n.peer_count()).unwrap_or(0)
    }

    pub fn peers_info(&self) -> Vec<PeerInfo> {
        self.network().map(|n| n.peers_info()).unwrap_or_default()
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

    /// Find a transaction in the active chain or mempool.
    /// Returns `(tx, block_height_if_confirmed, block_hash_if_confirmed)`.
    pub fn find_transaction(&self, txid: &Hash32) -> Option<(Transaction, Option<u64>, Option<Hash32>)> {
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
        inner
            .mempool
            .get(txid)
            .map(|tx| (tx.clone(), None, None))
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
        validate_block(block, &headers, &parent_state, &*self.engine, Some(unix_now()))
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
                    inner.orphans.get(&hash).map(|b| b.header.height).unwrap_or(0),
                    &hex_encode(&parent_hash)[..16]
                );
            }
            return Ok(ImportOutcome::Orphan { missing_parent: parent_hash });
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
            let new_blocks: Vec<Block> = new_chain_hashes
                .iter()
                .map(|h| inner.blocks[h].clone())
                .collect();
            let new_state = ChainState::from_blocks(&new_blocks);
            let old_blocks = blocks_for_chain(inner, active_tip)?;
            // A pure tip extension keeps the old active chain as a prefix.
            let is_reorg = !new_chain_hashes.starts_with(&inner.active_chain);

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
            active_chain_changed = true;
            eprintln!(
                "[chain] active tip height={} hash={} (reorg={})",
                inner.state.height,
                &hex_encode(&inner.state.tip_hash)[..16],
                is_reorg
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
        let outcome = {
            let Ok(mut inner) = self.inner.lock() else {
                return Vec::new();
            };
            self.import_block_locked(&mut inner, block.clone(), now)
        };
        match outcome {
            Ok(ImportOutcome::Added { .. }) => {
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
                vec![Message::GetBlock { hash: missing_parent }]
            }
            Err(e) => {
                eprintln!("[chain] rejected block {}: {e}", &hex_encode(&hash)[..16]);
                Vec::new()
            }
        }
    }

    // ------------------------------------------------------------------
    // Transactions and mining
    // ------------------------------------------------------------------

    pub fn submit_transaction(&self, tx: Transaction, broadcast: bool) -> Result<Hash32, CoreError> {
        let txid = tx.txid();
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| CoreError::Storage("node state mutex poisoned".into()))?;
            let next_height = inner.state.height + 1;
            let NodeInner { mempool, state, .. } = &mut *inner;
            mempool.add(tx.clone(), state, next_height)?;
            eprintln!("[mempool] accepted tx {} (size {} bytes)", &hex_encode(&txid)[..16], tx.total_proof_bytes());
        }
        if broadcast {
            self.broadcast(&Message::NewTx { tx });
        }
        Ok(txid)
    }

    /// Mine one block paying the subsidy to `address`, including valid mempool
    /// transactions. Retries if another block changes the tip while hashing.
    pub fn mine_one(&self, address: &Address) -> Result<Hash32, CoreError> {
        address.validate()?;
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
            let ts = unix_now().max(prev_ts);
            let mut header = Block::header_with_root(height, prev_hash, ts, bits, txs.clone());
            header.version = BLOCK_VERSION;
            header.nonce = 0;
            let mut block = Block { header, transactions: txs };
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
        Err(CoreError::Consensus("could not mine a stable block after retries".into()))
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

    pub fn wallet_new_address(&self) -> Result<(u32, Address), CoreError> {
        let mut w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        let (idx, addr) = w.allocate_address();
        w.save(&self.wallet_path)?;
        Ok((idx, addr))
    }

    pub fn wallet_addresses(&self) -> Vec<(u32, Address)> {
        let Ok(w) = self.wallet.lock() else {
            return Vec::new();
        };
        (0..w.next_index()).map(|i| (i, w.address_at(i))).collect()
    }

    pub fn wallet_address_count(&self) -> usize {
        self.wallet.lock().map(|w| w.next_index() as usize).unwrap_or(0)
    }

    pub fn wallet_default_address(&self) -> Result<Address, CoreError> {
        let w = self
            .wallet
            .lock()
            .map_err(|_| CoreError::Wallet("wallet mutex poisoned".into()))?;
        w.latest_address()
            .map(|(_, a)| a)
            .ok_or_else(|| CoreError::Wallet("wallet has no address; call getnewaddress first".into()))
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
        for bh in &inner.active_chain {
            if let Some(block) = inner.blocks.get(bh) {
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
                let addr = Address::decode(s).map_err(|e| CoreError::Wallet(format!("invalid address: {e}")))?;
                if compress_point(&(view * generator_g())) != addr.view_pub {
                    return Err(CoreError::Wallet(
                        "view key does not correspond to the supplied address".into(),
                    ));
                }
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
                        "scanoutputs requires either an address (view-only scan) or a spend key".into(),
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
        let block = Block { header, transactions: vec![tx] };
        validate_genesis(&block, &engine)?;
        Ok(block)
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
            listen_addr: if listen_addr.is_empty() { None } else { Some(listen_addr) },
            agent: AGENT.to_string(),
        }
    }

    fn on_peer_connected(&self, remote: &VersionMessage) -> Vec<Message> {
        let local = self.local_version();
        let mut requests = Vec::new();
        if remote.height > local.height {
            requests.push(Message::GetBlocks {
                from_height: local.height + 1,
                limit: SYNC_BATCH,
            });
        } else if remote.height == local.height && remote.tip != local.tip {
            // Same height but different tip: fetch the remote tip and walk back
            // by parent hashes until the branches meet.
            requests.push(Message::GetBlock { hash: remote.tip });
        }
        requests
    }

    fn on_message(&self, message: Message) -> Vec<Message> {
        match message {
            Message::Version(_) => Vec::new(),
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
                    // Full batch made progress: ask for the next chunk.
                    replies.push(Message::GetBlocks {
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
            Message::Block { block } | Message::NewBlock { block } => self.import_from_peer(block),
            Message::NewTx { tx } => {
                // submit_transaction re-broadcasts only on first acceptance.
                let _ = self.submit_transaction(tx, true);
                Vec::new()
            }
        }
    }

    fn on_peer_disconnected(&self) {}
}


