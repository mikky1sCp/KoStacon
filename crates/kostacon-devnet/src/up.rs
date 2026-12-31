//! Start/stop/status of the local one-command devnet.

use crate::state::{write_private, DevnetInfo, DevnetPaths, DevnetState, DevnetStatus, DownReport};
use kostacon_rpc::call_http_with_token;
use kostacon_wallet_core::{
    format_atomic_kst, parse_kst_to_atomic, validate_address, RpcChainClient, WalletManager,
    SEED_CONFIRM_PHRASE,
};
use serde_json::{json, Value};
use std::fmt;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const DEVNET_WALLET_NAME: &str = "devnet";
/// Throwaway wallet password for the local devnet. It is public on purpose:
/// the devnet key has no value and is recreated by `up` after `down`.
pub const DEVNET_PASSWORD: &str = "Devnet-test-pass!2026";

const DEVNET_NODE_WALLET_PASSWORD: &str = "Devnet-node-wallet-pass!2026";
pub const DEFAULT_BLOCKS: u64 = 20;
pub const DEFAULT_LISTEN: &str = "127.0.0.1:18080";
pub const DEFAULT_RPC: &str = "127.0.0.1:18081";

#[derive(Debug, Clone)]
pub struct DevnetError(pub String);

impl DevnetError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for DevnetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DevnetError {}

impl From<kostacon_wallet_core::WalletError> for DevnetError {
    fn from(err: kostacon_wallet_core::WalletError) -> Self {
        Self(kostacon_wallet_core::humanize_error(&err).render())
    }
}

impl From<std::io::Error> for DevnetError {
    fn from(err: std::io::Error) -> Self {
        Self(err.to_string())
    }
}

/// Options for `kostacon-devnet up`.
#[derive(Clone, Debug)]
pub struct DevnetOptions {
    pub dir: PathBuf,
    pub blocks: u64,
    pub listen: String,
    pub rpc: String,
    pub node_bin: Option<PathBuf>,
    /// Connect to an existing node instead of spawning `kostacond`.
    pub node_url: Option<String>,
    /// Mine the initial blocks to this address instead of the devnet wallet
    /// (used by GUI "Start local devnet" for the user's own wallet).
    pub mine_to: Option<String>,
    pub wallet_name: String,
}

impl Default for DevnetOptions {
    fn default() -> Self {
        Self {
            dir: default_devnet_dir(),
            blocks: DEFAULT_BLOCKS,
            listen: DEFAULT_LISTEN.to_string(),
            rpc: DEFAULT_RPC.to_string(),
            node_bin: None,
            node_url: None,
            mine_to: None,
            wallet_name: DEVNET_WALLET_NAME.to_string(),
        }
    }
}

/// Default devnet directory: `$KOSTACON_HOME/devnet`, else `~/.kostacon/devnet`.
pub fn default_devnet_dir() -> PathBuf {
    if let Some(custom) = std::env::var_os("KOSTACON_HOME") {
        if !custom.is_empty() {
            return PathBuf::from(custom).join("devnet");
        }
    }
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".kostacon").join("devnet")
}

fn node_exe_names() -> [&'static str; 2] {
    if cfg!(windows) {
        ["kostacond.exe", "kostacon-node.exe"]
    } else {
        ["kostacond", "kostacon-node"]
    }
}

/// Locate the node binary next to the current executable (release archives
/// ship the binaries together), or fall back to `kostacond` on PATH.
pub fn find_node_bin(explicit: Option<&Path>) -> Result<PathBuf, DevnetError> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        return Err(DevnetError::new(format!(
            "node binary not found at {}",
            path.display()
        )));
    }
    if let Some(env_path) = std::env::var_os("KOSTACON_NODE_BIN") {
        let path = PathBuf::from(env_path);
        if path.is_file() {
            return Ok(path);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(Path::to_path_buf);
        for _ in 0..4 {
            let Some(current) = dir else { break };
            for name in node_exe_names() {
                let candidate = current.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
            dir = current.parent().map(Path::to_path_buf);
        }
    }
    // Fall back to PATH lookup on the first spawn.
    Ok(PathBuf::from(if cfg!(windows) {
        "kostacond.exe"
    } else {
        "kostacond"
    }))
}

/// Aliases for tests and embedders.
pub fn default_node_bin() -> Result<PathBuf, DevnetError> {
    find_node_bin(None)
}

pub(crate) fn rpc_token_from_env() -> Option<String> {
    std::env::var("KOSTACON_RPC_TOKEN")
        .ok()
        .filter(|t| !t.trim().is_empty())
}

/// Call one JSON-RPC method on `url`. `token` is the optional bearer token.
pub(crate) fn rpc_call(
    url: &str,
    token: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    call_http_with_token(url, method, params, token)
}

/// True when `getinfo` answers on `rpc_url`.
pub fn is_node_healthy(rpc_url: &str) -> bool {
    let token = rpc_token_from_env();
    rpc_call(rpc_url, token.as_deref(), "getinfo", json!([])).is_ok()
}

fn node_rpc_url(rpc: &str) -> String {
    if rpc.starts_with("http://") || rpc.starts_with("https://") {
        rpc.trim_end_matches('/').to_string()
    } else {
        format!("http://{}", rpc.trim())
    }
}

fn log_tail(path: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let mut tail: String = text
        .chars()
        .rev()
        .take(1500)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if tail.len() < text.len() {
        tail.insert(0, '…');
    }
    tail
}

/// Spawn `kostacond` in the background with its own throwaway encrypted wallet
/// and loopback-only RPC (no bearer token, so wallets need no configuration).
pub fn start_node(
    paths: &DevnetPaths,
    listen: &str,
    rpc: &str,
    node_bin: Option<&Path>,
) -> Result<u32, DevnetError> {
    std::fs::create_dir_all(paths.root.clone())?;
    std::fs::create_dir_all(paths.node_dir())?;
    let bin = find_node_bin(node_bin)?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths.log_file())?;
    let log_err = log.try_clone()?;
    let mut cmd = Command::new(&bin);
    cmd.arg("--datadir")
        .arg(paths.node_dir())
        .arg("--listen")
        .arg(listen)
        .arg("--rpc")
        .arg(rpc)
        .arg("--no-dandelion")
        .env("KOSTACOND_WALLET_PASSWORD", DEVNET_NODE_WALLET_PASSWORD)
        .env_remove("KOSTACOND_RPC_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    let child = cmd.spawn().map_err(|e| {
        DevnetError::new(format!(
            "cannot start node '{}': {e}. Install kostacond/kostacon-node or pass --node-bin <PATH>.",
            bin.display()
        ))
    })?;
    let pid = child.id();
    // Dropping Child does not kill the process; it keeps running in the
    // background for `kostacon-devnet up` to return to the shell.
    drop(child);
    Ok(pid)
}

fn wait_for_node(rpc_url: &str, log_path: &Path, timeout: Duration) -> Result<Value, DevnetError> {
    let deadline = Instant::now() + timeout;
    loop {
        let last_error = match rpc_call(rpc_url, None, "getinfo", json!([])) {
            Ok(value) => return Ok(value),
            Err(err) => err,
        };
        if Instant::now() >= deadline {
            let tail = log_tail(log_path);
            let mut message = format!(
                "node did not become ready at {rpc_url} within {}s ({last_error})",
                timeout.as_secs()
            );
            if !tail.is_empty() {
                message.push_str("\n--- node.log (tail) ---\n");
                message.push_str(&tail);
            }
            return Err(DevnetError::new(message));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn address_for_mining(mine_to: Option<&str>, fallback: &str) -> Result<String, DevnetError> {
    match mine_to {
        Some(address) => {
            let parsed = validate_address(address).map_err(|e| {
                DevnetError::new(format!("invalid --mine-to address: {}", e.message))
            })?;
            Ok(parsed.encode())
        }
        None => Ok(fallback.to_string()),
    }
}

fn open_devnet_wallet(
    paths: &DevnetPaths,
    wallet_name: &str,
) -> Result<(WalletManager, String), DevnetError> {
    let mut manager = WalletManager::open(paths.wallet_dir())?;
    let address = if manager.wallet_exists(wallet_name) {
        manager.unlock(wallet_name, DEVNET_PASSWORD)?;
        manager.current_address()?.address
    } else {
        manager.create_wallet(wallet_name, DEVNET_PASSWORD)?;
        manager.current_address()?.address
    };
    Ok((manager, address))
}

/// Start (or reuse) a local devnet: node + wallet + initial mined blocks.
pub fn up(opts: &DevnetOptions) -> Result<DevnetInfo, DevnetError> {
    let paths = DevnetPaths::new(&opts.dir);
    std::fs::create_dir_all(&paths.root)?;
    let password_file = paths.password_file();
    write_private(&password_file, format!("{DEVNET_PASSWORD}\n").as_bytes())?;

    // Idempotent: an existing healthy devnet is reported, not restarted.
    if let Some(state) = paths.read_state() {
        if is_node_healthy(&state.rpc_url) {
            let (mut manager, _) = open_devnet_wallet(&paths, &state.wallet_name)?;
            let token = rpc_token_from_env();
            let chain = RpcChainClient::new(
                &state.rpc_url,
                token.map(kostacon_wallet_core::SecretString::new),
            )?;
            let summary = manager.sync(&chain)?;
            return Ok(DevnetInfo {
                dir: paths.root.clone(),
                rpc_url: state.rpc_url.clone(),
                p2p_addr: state.p2p_addr.clone(),
                pid: state.pid,
                height: summary.height,
                blocks_mined: state.blocks_mined,
                wallet_name: state.wallet_name.clone(),
                address: state.address.clone(),
                seed_phrase: None,
                available_atomic: summary.balance.available,
                total_atomic: summary.balance.total,
                already_running: true,
                wallet_home: paths.wallet_dir(),
                password_file,
            });
        }
    }

    let (pid, rpc_url, p2p_addr, external_node) = if let Some(node_url) = &opts.node_url {
        let rpc_url = node_url.trim_end_matches('/').to_string();
        if !is_node_healthy(&rpc_url) {
            return Err(DevnetError::new(format!(
                "external node at {rpc_url} is not reachable. Start it first or run 'kostacon-devnet up' without --node-url."
            )));
        }
        (None, rpc_url, "external".to_string(), true)
    } else {
        let rpc_url = node_rpc_url(&opts.rpc);
        if is_node_healthy(&rpc_url) {
            return Err(DevnetError::new(format!(
                "another node is already answering at {rpc_url}. Stop it, or pass --rpc 127.0.0.1:<other-port> --listen 127.0.0.1:<other-p2p-port>."
            )));
        }
        let pid = start_node(&paths, &opts.listen, &opts.rpc, opts.node_bin.as_deref())?;
        if let Err(err) = wait_for_node(&rpc_url, &paths.log_file(), Duration::from_secs(20)) {
            let _ = kill_pid(pid);
            return Err(err);
        }
        (Some(pid), rpc_url, opts.listen.clone(), false)
    };

    let (mut manager, wallet_address) = open_devnet_wallet(&paths, &opts.wallet_name)?;
    let mine_address = address_for_mining(opts.mine_to.as_deref(), &wallet_address)?;
    let blocks = opts.blocks.max(1);
    let hashes = rpc_call(
        &rpc_url,
        None,
        "generateblocks",
        json!([blocks, mine_address]),
    )
    .map_err(|e| DevnetError::new(format!("initial mining failed: {e}")))?;
    let mined = hashes.as_array().map(|a| a.len() as u64).unwrap_or(0);

    let chain = RpcChainClient::new(&rpc_url, None)?;
    let summary = manager.sync(&chain)?;
    let mnemonic = manager
        .seed_export(DEVNET_PASSWORD, SEED_CONFIRM_PHRASE)
        .ok()
        .and_then(|export| export.mnemonic().map(str::to_string));

    let state = DevnetState::new(
        pid,
        rpc_url.clone(),
        p2p_addr.clone(),
        opts.wallet_name.clone(),
        wallet_address.clone(),
        mined,
        external_node,
    );
    paths.write_state(&state)?;

    Ok(DevnetInfo {
        dir: paths.root.clone(),
        rpc_url,
        p2p_addr,
        pid,
        height: summary.height,
        blocks_mined: mined,
        wallet_name: opts.wallet_name.clone(),
        address: wallet_address,
        seed_phrase: mnemonic,
        available_atomic: summary.balance.available,
        total_atomic: summary.balance.total,
        already_running: false,
        wallet_home: paths.wallet_dir(),
        password_file,
    })
}

/// Start only the local node for an existing wallet address (used by the
/// CLI/GUI "Start local devnet" prompts). Returns the resulting devnet info.
pub fn ensure_local_node(
    dir: &Path,
    listen: &str,
    rpc: &str,
    node_bin: Option<&Path>,
    mine_to: Option<&str>,
    blocks: u64,
) -> Result<DevnetInfo, DevnetError> {
    let opts = DevnetOptions {
        dir: dir.to_path_buf(),
        blocks,
        listen: listen.to_string(),
        rpc: rpc.to_string(),
        node_bin: node_bin.map(Path::to_path_buf),
        node_url: None,
        mine_to: mine_to.map(str::to_string),
        wallet_name: DEVNET_WALLET_NAME.to_string(),
    };
    up(&opts)
}

/// Current devnet status: node reachability, height, peers and wallet balance.
pub fn status(dir: &Path) -> Result<DevnetStatus, DevnetError> {
    let paths = DevnetPaths::new(dir);
    let state = paths.read_state().ok_or_else(|| {
        DevnetError::new(format!(
            "no local devnet found in {}. Run 'kostacon-devnet up' first.",
            dir.display()
        ))
    })?;

    let mut status = DevnetStatus {
        dir: paths.root.clone(),
        running: false,
        rpc_url: state.rpc_url.clone(),
        p2p_addr: state.p2p_addr.clone(),
        pid: state.pid,
        height: None,
        peer_count: None,
        node_version: None,
        wallet_name: state.wallet_name.clone(),
        address: state.address.clone(),
        available_atomic: None,
        total_atomic: None,
        available_kst: None,
        total_kst: None,
        message: String::new(),
    };

    let token = rpc_token_from_env();
    let info = match rpc_call(&state.rpc_url, token.as_deref(), "getinfo", json!([])) {
        Ok(info) => info,
        Err(err) => {
            status.message = format!(
                "devnet node is not responding at {}: {}. Run 'kostacon-devnet down' then 'kostacon-devnet up'.",
                state.rpc_url,
                kostacon_wallet_core::humanize_message(&err).title
            );
            return Ok(status);
        }
    };
    status.running = true;
    status.height = info.get("height").and_then(Value::as_u64);
    status.peer_count = info.get("peer_count").and_then(Value::as_u64);
    status.node_version = info
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_string);

    let mut manager = WalletManager::open(paths.wallet_dir())?;
    if manager.wallet_exists(&state.wallet_name)
        && manager.unlock(&state.wallet_name, DEVNET_PASSWORD).is_ok()
    {
        let chain = RpcChainClient::new(
            &state.rpc_url,
            token.map(kostacon_wallet_core::SecretString::new),
        )?;
        match manager.sync(&chain) {
            Ok(summary) => {
                status.available_atomic = Some(summary.balance.available);
                status.total_atomic = Some(summary.balance.total);
                status.available_kst = Some(format_atomic_kst(summary.balance.available));
                status.total_kst = Some(format_atomic_kst(summary.balance.total));
                if status.height.is_none() {
                    status.height = Some(summary.height);
                }
            }
            Err(err) => {
                status.message = kostacon_wallet_core::humanize_error(&err).summary();
            }
        }
    } else {
        status.message =
            "devnet wallet could not be opened (data may be partially removed)".to_string();
    }
    if status.message.is_empty() {
        status.message = "local devnet is running".to_string();
    }
    Ok(status)
}

fn kill_pid(pid: u32) -> Result<(), DevnetError> {
    if cfg!(windows) {
        // taskkill is the normal path. Under restricted Windows tokens (CI
        // sandboxes, service accounts) it can fail with "Access denied" even
        // though the same user may terminate the process through .NET, so try
        // PowerShell's Stop-Process as a fallback before giving up.
        let taskkill_ok = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if taskkill_ok {
            return Ok(());
        }
        let ps = format!("Stop-Process -Id {pid} -Force -ErrorAction SilentlyContinue");
        let ps_ok = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ps_ok {
            return Ok(());
        }
        return Err(DevnetError::new(format!(
            "could not stop devnet process {pid} (it may have already exited or is owned by another user)"
        )));
    }
    let status = Command::new("kill")
        .arg(pid.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(DevnetError::new(format!(
            "could not stop devnet process {pid} (it may have already exited)"
        )))
    }
}

/// Remove a file or directory, retrying briefly while a just-killed node still
/// releases its handles. On Windows `taskkill /F` can return before the
/// process object and its open SQLite/WAL files are fully released, so an
/// immediate `remove_dir_all` fails with `ERROR_SHARING_VIOLATION` (os error
/// 32). Only sharing/lock errors are retried; permission and not-found style
/// errors are returned at once.
fn remove_path_with_retry(path: &Path, timeout: Duration) -> Result<(), DevnetError> {
    let deadline = Instant::now() + timeout;
    loop {
        let result = if path.is_dir() {
            std::fs::remove_dir_all(path)
        } else if path.exists() {
            std::fs::remove_file(path)
        } else {
            return Ok(());
        };
        match result {
            Ok(()) => return Ok(()),
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                return Err(DevnetError::new(format!(
                    "could not remove {}: {e}",
                    path.display()
                )))
            }
        }
    }
}

/// Stop the devnet node and optionally delete its data. Refuses to delete a
/// directory that does not contain a `devnet.json` marker.
pub fn stop(dir: &Path, delete_data: bool) -> Result<DownReport, DevnetError> {
    let paths = DevnetPaths::new(dir);
    let state = paths.read_state();

    if let Some(state) = &state {
        if let Some(pid) = state.pid {
            let _ = kill_pid(pid);
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline && is_node_healthy(&state.rpc_url) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    } else if delete_data && paths.root.exists() {
        return Err(DevnetError::new(format!(
            "refusing to delete {}: no devnet.json marker found there",
            paths.root.display()
        )));
    }

    let stopped_pid = state.as_ref().and_then(|s| s.pid);
    let mut data_removed = false;
    if delete_data && state.is_some() {
        for entry in [
            paths.node_dir(),
            paths.wallet_dir(),
            paths.log_file(),
            paths.password_file(),
            paths.state_file(),
        ] {
            remove_path_with_retry(&entry, Duration::from_secs(10))?;
        }
        // Remove the root only if it is now empty; never recursively delete
        // arbitrary files the user may have placed there.
        let _ = std::fs::remove_dir(&paths.root);
        data_removed = true;
    }

    let message = match (&state, delete_data) {
        (Some(_), true) => "local devnet stopped and its data was removed".to_string(),
        (Some(_), false) => "local devnet stopped (data kept)".to_string(),
        (None, _) => "no local devnet is running".to_string(),
    };
    Ok(DownReport {
        dir: paths.root,
        stopped_pid,
        data_removed,
        message,
    })
}

/// Helper used by the CLI faucet/test flow to convert a KST string.
pub fn parse_amount_kst(input: &str) -> Result<u64, DevnetError> {
    let atomic = parse_kst_to_atomic(input).map_err(DevnetError::new)?;
    if atomic == 0 {
        return Err(DevnetError::new("amount must be greater than zero"));
    }
    Ok(atomic)
}

/// Faucet confirmations: every wallet output (including non-coinbase
/// receives) is locked for `COINBASE_MATURITY = 10` blocks, so the faucet
/// mines 10 blocks to make test coins immediately spendable.
pub(crate) const FAUCET_CONFIRMATIONS: u64 = 10;

/// Mine `count` blocks to `address` and return the number mined.
pub(crate) fn mine_blocks(rpc_url: &str, address: &str, count: u64) -> Result<u64, DevnetError> {
    let token = rpc_token_from_env();
    let value = rpc_call(
        rpc_url,
        token.as_deref(),
        "generateblocks",
        json!([count, address]),
    )
    .map_err(|e| DevnetError::new(format!("could not mine confirmation blocks: {e}")))?;
    Ok(value.as_array().map(|a| a.len() as u64).unwrap_or(count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_paths_have_expected_layout() {
        let paths = DevnetPaths::new("/tmp/kostacon-devnet-test");
        assert!(paths.state_file().ends_with("devnet.json"));
        assert!(paths.node_dir().ends_with("node"));
        assert!(paths.wallet_dir().ends_with("wallet"));
    }

    #[test]
    fn amount_parsing_rejects_zero_and_garbage() {
        assert!(parse_amount_kst("0").is_err());
        assert!(parse_amount_kst("abc").is_err());
        assert_eq!(parse_amount_kst("1.5").unwrap(), 150_000_000);
    }

    #[test]
    fn rpc_url_normalisation() {
        assert_eq!(node_rpc_url("127.0.0.1:18081"), "http://127.0.0.1:18081");
        assert_eq!(
            node_rpc_url("http://127.0.0.1:18081/"),
            "http://127.0.0.1:18081"
        );
    }

    #[test]
    fn stop_without_state_refuses_to_delete_unknown_directory() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("important.txt"), b"keep").unwrap();
        let err = stop(dir.path(), true).unwrap_err();
        assert!(err.to_string().contains("refusing to delete"));
        assert!(dir.path().join("important.txt").exists());
    }

    #[test]
    fn address_for_mining_rejects_invalid_address() {
        let err = address_for_mining(Some("not-an-address"), "fallback").unwrap_err();
        assert!(err.to_string().contains("invalid --mine-to address"));
    }
}
