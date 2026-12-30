//! Chain access used by wallet-core. Production wallets talk to a KoStacon node
//! over JSON-RPC v3; tests use the deterministic in-memory chain behind the
//! `test-support` feature. Private keys never leave the local process.
//!
//! Sync strategy: fetch active-chain blocks with `getblock(height, 0)` (raw
//! JSON-rpc serialization), validate their heights on arrival, rebuild the
//! decoy/UTXO state locally and scan outputs with the wallet's own view/spend
//! keys. `sendrawtransaction` receives an already signed transaction.

use crate::error::WalletError;
use crate::security::SecretString;
use crate::settings::validate_node_url;
use kostacon_core::types::{Block, Transaction};
use kostacon_crypto::hash::hex_decode;
use kostacon_rpc::call_http_with_token;
use serde_json::{json, Value};
use std::fmt;
use std::path::PathBuf;

/// Minimal chain interface needed for local wallet operation.
pub trait ChainClient: Send + Sync {
    /// Height of the node's active chain tip (genesis is height 0).
    fn height(&self) -> Result<u64, WalletError>;
    /// Fetch one active-chain block by height.
    fn block(&self, height: u64) -> Result<Block, WalletError>;
    /// Submit a signed transaction and return its txid (hex).
    fn send_raw_transaction(&self, tx: &Transaction) -> Result<String, WalletError>;

    /// Optional human-readable endpoint, used by tests and diagnostics.
    fn endpoint(&self) -> Option<&str> {
        None
    }
}

/// JSON-RPC v3 chain client. HTTP works everywhere; HTTPS requires the `tls`
/// feature and a CA bundle path. The bearer token is optional and redacted in
/// `Debug`; it is never persisted in settings.
pub struct RpcChainClient {
    url: String,
    token: Option<SecretString>,
    ca_cert_path: Option<PathBuf>,
}

impl fmt::Debug for RpcChainClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RpcChainClient")
            .field("url", &self.url)
            .field("token", &self.token.as_ref().map(|_| "[REDACTED]"))
            .field("ca_cert_path", &self.ca_cert_path)
            .finish()
    }
}

impl RpcChainClient {
    /// Create a client for `http://` or `https://` node URL. `token` is the
    /// optional bearer token (also read from `KOSTACON_RPC_TOKEN` by the CLI).
    pub fn new(url: &str, token: Option<SecretString>) -> Result<Self, WalletError> {
        let url = validate_node_url(url)?;
        if url.starts_with("https://") && !cfg!(feature = "tls") {
            return Err(WalletError::Chain(
                "HTTPS node URL requires building with the wallet-core 'tls' feature".into(),
            ));
        }
        Ok(Self {
            url,
            token,
            ca_cert_path: None,
        })
    }

    /// Use a custom PEM CA bundle for HTTPS (mTLS client identities are a node
    /// operator concern and are not stored by the wallet).
    pub fn with_ca_cert(mut self, path: impl Into<PathBuf>) -> Self {
        self.ca_cert_path = Some(path.into());
        self
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn has_token(&self) -> bool {
        self.token.as_ref().is_some_and(|t| !t.is_empty())
    }

    fn call_once(&self, method: &str, params: Value) -> Result<Value, String> {
        let token = self.token.as_ref().map(|t| t.expose());
        if self.url.starts_with("https://") {
            #[cfg(feature = "tls")]
            {
                let ca = self.ca_cert_path.as_deref().ok_or_else(|| {
                    "HTTPS requires a CA certificate path (--rpc-ca); the system trust store is intentionally not assumed".to_string()
                })?;
                kostacon_rpc::call_https_with_token(&self.url, method, params, token, ca, None)
            }
            #[cfg(not(feature = "tls"))]
            {
                let _ = method;
                let _ = params;
                let _ = token;
                Err("HTTPS requires the wallet-core 'tls' feature".to_string())
            }
        } else {
            call_http_with_token(&self.url, method, params, token)
        }
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, WalletError> {
        // A loopback/node socket can be reset transiently while a node is busy
        // (and Windows reports that as a hard read error). Read-only RPCs are
        // idempotent, so retry them once on transport failures. State-changing
        // calls (sendrawtransaction) are never retried automatically: a lost
        // response may still mean the transaction reached the mempool.
        let read_only = matches!(
            method,
            "getblockcount" | "getblock" | "getinfo" | "help" | "health" | "ready"
        );
        let mut attempt = 0u8;
        loop {
            match self.call_once(method, params.clone()) {
                Ok(value) => return Ok(value),
                Err(error) => {
                    let transient = error.starts_with("read RPC response")
                        || error.starts_with("connect RPC")
                        || error.starts_with("write RPC request")
                        || error.starts_with("read HTTPS response")
                        || error.starts_with("write HTTPS request");
                    if read_only && transient && attempt == 0 {
                        attempt = 1;
                        std::thread::sleep(std::time::Duration::from_millis(40));
                        continue;
                    }
                    return Err(WalletError::Chain(error));
                }
            }
        }
    }

    /// Fetch node information (`getinfo`) for Settings -> Test connection.
    pub fn node_info(&self) -> Result<Value, WalletError> {
        self.call("getinfo", json!([]))
    }
}

impl ChainClient for RpcChainClient {
    fn height(&self) -> Result<u64, WalletError> {
        let value = self.call("getblockcount", json!([]))?;
        value
            .as_u64()
            .ok_or_else(|| WalletError::Chain("getblockcount returned a non-integer".into()))
    }

    fn block(&self, height: u64) -> Result<Block, WalletError> {
        let value = self.call("getblock", json!([height, 0]))?;
        let hex = value.as_str().ok_or_else(|| {
            WalletError::Chain(format!("getblock({height}) did not return raw hex"))
        })?;
        let bytes = hex_decode(hex.trim())
            .map_err(|e| WalletError::Chain(format!("getblock({height}) invalid hex: {e}")))?;
        let block: Block = serde_json::from_slice(&bytes)
            .map_err(|e| WalletError::Chain(format!("getblock({height}) decode block: {e}")))?;
        if block.header.height != height {
            return Err(WalletError::Chain(format!(
                "node returned block height {} when {height} was requested",
                block.header.height
            )));
        }
        Ok(block)
    }

    fn send_raw_transaction(&self, tx: &Transaction) -> Result<String, WalletError> {
        let tx_value = serde_json::to_value(tx)?;
        let value = self.call("sendrawtransaction", json!([tx_value]))?;
        value.as_str().map(str::to_string).ok_or_else(|| {
            WalletError::Chain("sendrawtransaction returned a non-string txid".into())
        })
    }

    fn endpoint(&self) -> Option<&str> {
        Some(&self.url)
    }
}

/// Deterministic in-memory chain for integration tests of wallet-core, CLI,
/// TUI and GUI. It is compiled only with the `test-support` feature and is
/// never part of a production wallet build.
#[cfg(feature = "test-support")]
#[derive(Clone)]
pub struct MemoryChain {
    inner: std::sync::Arc<std::sync::Mutex<MemoryChainState>>,
}

#[cfg(feature = "test-support")]
struct MemoryChainState {
    fixture: kostacon_test_utils::TestFixture,
    pending: Vec<Transaction>,
}

#[cfg(feature = "test-support")]
impl fmt::Debug for MemoryChain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f.debug_struct("MemoryChain")
            .field("height", &state.fixture.state.height)
            .field("pending", &state.pending.len())
            .finish()
    }
}

#[cfg(feature = "test-support")]
impl MemoryChain {
    /// Build a funded deterministic chain for `seed` with synthetic coinbase
    /// blocks paying the wallet at address index 0. At least 18 funding blocks
    /// are recommended so a default ring of 8 can be assembled.
    pub fn from_seed(seed: [u8; 32], funding_blocks: u64) -> Self {
        Self {
            inner: std::sync::Arc::new(std::sync::Mutex::new(MemoryChainState {
                fixture: kostacon_test_utils::TestFixture::with_seed(seed, funding_blocks),
                pending: Vec::new(),
            })),
        }
    }

    /// Build a chain whose coinbase outputs pay `wallet.address_at(0)`.
    /// Wallets restored from the same mnemonic derive the same address.
    pub fn from_wallet(wallet: &kostacon_wallet::Wallet, funding_blocks: u64) -> Self {
        Self::from_seed(wallet.seed_bytes(), funding_blocks)
    }

    /// Submit a transaction (validated when the next block is mined).
    pub fn submit(&self, tx: Transaction) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.pending.push(tx);
    }

    /// Mine all pending transactions plus a coinbase into the next valid block.
    pub fn mine_pending(&self) -> Option<Block> {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if state.pending.is_empty() {
            return None;
        }
        let pending = std::mem::take(&mut state.pending);
        Some(state.fixture.mine_next_block(pending))
    }

    /// Mine an empty (coinbase-only) block.
    pub fn mine_empty(&self) -> Block {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.fixture.mine_empty_block()
    }

    pub fn pending(&self) -> Vec<Transaction> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.pending.clone()
    }

    pub fn pending_len(&self) -> usize {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.pending.len()
    }

    pub fn blocks(&self) -> Vec<Block> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.fixture.blocks.clone()
    }
}

#[cfg(feature = "test-support")]
impl ChainClient for MemoryChain {
    fn height(&self) -> Result<u64, WalletError> {
        let state = self
            .inner
            .lock()
            .map_err(|_| WalletError::Chain("memory chain mutex poisoned".into()))?;
        Ok(state.fixture.state.height)
    }

    fn block(&self, height: u64) -> Result<Block, WalletError> {
        let state = self
            .inner
            .lock()
            .map_err(|_| WalletError::Chain("memory chain mutex poisoned".into()))?;
        state
            .fixture
            .blocks
            .get(height as usize)
            .cloned()
            .ok_or_else(|| {
                WalletError::Chain(format!("memory chain has no block at height {height}"))
            })
    }

    fn send_raw_transaction(&self, tx: &Transaction) -> Result<String, WalletError> {
        let txid = kostacon_crypto::hash::hex_encode(&tx.txid());
        self.submit(tx.clone());
        Ok(txid)
    }

    fn endpoint(&self) -> Option<&str> {
        Some("memory://test-chain")
    }
}
