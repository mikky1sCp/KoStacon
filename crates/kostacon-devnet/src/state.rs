//! On-disk devnet layout and public result types.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};

pub const DEVNET_STATE_FILE: &str = "devnet.json";
pub const DEVNET_PASSWORD_FILE: &str = "password.txt";
pub const DEVNET_LOG_FILE: &str = "node.log";

/// Directory layout for one local devnet:
/// ```text
/// <dir>/
///   devnet.json    state (pid, rpc url, wallet address; no seed)
///   password.txt   fixed throwaway wallet password (mode 0600 on Unix)
///   node.log       kostacond stdout/stderr
///   node/          kostacond datadir (chain.sqlite, wallet.json)
///   wallet/        wallet-core home with the "devnet" wallet
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevnetPaths {
    pub root: PathBuf,
}

impl DevnetPaths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn state_file(&self) -> PathBuf {
        self.root.join(DEVNET_STATE_FILE)
    }
    pub fn password_file(&self) -> PathBuf {
        self.root.join(DEVNET_PASSWORD_FILE)
    }
    pub fn log_file(&self) -> PathBuf {
        self.root.join(DEVNET_LOG_FILE)
    }
    pub fn node_dir(&self) -> PathBuf {
        self.root.join("node")
    }
    pub fn wallet_dir(&self) -> PathBuf {
        self.root.join("wallet")
    }

    pub fn read_state(&self) -> Option<DevnetState> {
        let data = std::fs::read_to_string(self.state_file()).ok()?;
        serde_json::from_str(&data).ok()
    }

    pub fn write_state(&self, state: &DevnetState) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let data = serde_json::to_string_pretty(state)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        write_private(&self.state_file(), data.as_bytes())
    }
}

/// Persisted devnet state. Never contains the seed phrase or private keys.
/// The node RPC is unauthenticated on loopback for zero-token onboarding; the
/// wallet password is the fixed throwaway [`crate::DEVNET_PASSWORD`].
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DevnetState {
    pub version: u32,
    /// Pid of the spawned `kostacond`, or `None` for an external node.
    pub pid: Option<u32>,
    pub rpc_url: String,
    pub p2p_addr: String,
    pub wallet_name: String,
    pub address: String,
    pub blocks_mined: u64,
    pub created_at: u64,
    pub external_node: bool,
}

impl DevnetState {
    pub fn new(
        pid: Option<u32>,
        rpc_url: String,
        p2p_addr: String,
        wallet_name: String,
        address: String,
        blocks_mined: u64,
        external_node: bool,
    ) -> Self {
        Self {
            version: 1,
            pid,
            rpc_url,
            p2p_addr,
            wallet_name,
            address,
            blocks_mined,
            created_at: kostacon_wallet_core::unix_now(),
            external_node,
        }
    }
}

/// Result of `kostacon-devnet up`.
pub struct DevnetInfo {
    pub dir: PathBuf,
    pub rpc_url: String,
    pub p2p_addr: String,
    pub pid: Option<u32>,
    pub height: u64,
    pub blocks_mined: u64,
    pub wallet_name: String,
    pub address: String,
    /// Shown once by `up`; never persisted or logged by the library.
    pub seed_phrase: Option<String>,
    pub available_atomic: u64,
    pub total_atomic: u64,
    pub already_running: bool,
    pub wallet_home: PathBuf,
    pub password_file: PathBuf,
}

impl fmt::Debug for DevnetInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DevnetInfo")
            .field("dir", &self.dir)
            .field("rpc_url", &self.rpc_url)
            .field("height", &self.height)
            .field("address", &self.address)
            .field(
                "seed_phrase",
                &self.seed_phrase.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DevnetStatus {
    pub dir: PathBuf,
    pub running: bool,
    pub rpc_url: String,
    pub p2p_addr: String,
    pub pid: Option<u32>,
    pub height: Option<u64>,
    pub peer_count: Option<u64>,
    pub node_version: Option<String>,
    pub wallet_name: String,
    pub address: String,
    pub available_atomic: Option<u64>,
    pub total_atomic: Option<u64>,
    pub available_kst: Option<String>,
    pub total_kst: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownReport {
    pub dir: PathBuf,
    pub stopped_pid: Option<u32>,
    pub data_removed: bool,
    pub message: String,
}

/// Best-effort `0600` on Unix; ignored elsewhere.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}
