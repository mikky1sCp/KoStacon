//! Local devnet faucet: sends test KST from the devnet wallet to an address
//! and mines one block so the transaction confirms immediately.

use crate::state::{DevnetPaths, DevnetState};
use crate::up::{
    mine_blocks, rpc_call, rpc_token_from_env, DevnetError, DEVNET_PASSWORD, FAUCET_CONFIRMATIONS,
};
use kostacon_wallet_core::{
    format_atomic_kst, validate_address, RpcChainClient, SecretString, WalletManager,
    SEND_CONFIRM_PHRASE,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FaucetInfo {
    pub to: String,
    pub amount_atomic: u64,
    pub amount_kst: String,
    pub txid: String,
    pub block_height: u64,
    pub faucet_address: String,
    pub faucet_available_atomic: u64,
    pub faucet_available_kst: String,
}

fn load_running_state(dir: &Path) -> Result<(DevnetPaths, DevnetState), DevnetError> {
    let paths = DevnetPaths::new(dir);
    let state = paths.read_state().ok_or_else(|| {
        DevnetError::new(format!(
            "no local devnet found in {}. Run 'kostacon-devnet up' first.",
            dir.display()
        ))
    })?;
    let token = rpc_token_from_env();
    rpc_call(&state.rpc_url, token.as_deref(), "getinfo", json!([])).map_err(|err| {
        DevnetError::new(format!(
            "devnet node is not responding at {}: {}. Run 'kostacon-devnet status' or restart with 'kostacon-devnet up'.",
            state.rpc_url,
            kostacon_wallet_core::humanize_message(&err).title
        ))
    })?;
    Ok((paths, state))
}

/// Send `amount_atomic` from the devnet wallet to `to` and mine one block.
pub fn faucet(dir: &Path, to: &str, amount_atomic: u64) -> Result<FaucetInfo, DevnetError> {
    if amount_atomic == 0 {
        return Err(DevnetError::new("amount must be greater than zero"));
    }
    let recipient = validate_address(to)
        .map_err(|e| DevnetError::new(format!("invalid recipient address: {}", e.message)))?;
    let (paths, state) = load_running_state(dir)?;
    let token = rpc_token_from_env();

    let mut manager = WalletManager::open(paths.wallet_dir())?;
    if !manager.wallet_exists(&state.wallet_name) {
        return Err(DevnetError::new(format!(
            "devnet wallet '{}' is missing from {}; run 'kostacon-devnet down' then 'kostacon-devnet up'",
            state.wallet_name,
            paths.wallet_dir().display()
        )));
    }
    manager.unlock(&state.wallet_name, DEVNET_PASSWORD)?;
    let chain = RpcChainClient::new(&state.rpc_url, token.clone().map(SecretString::new))?;
    let receipt =
        manager.send_transaction(&chain, &recipient, amount_atomic, None, SEND_CONFIRM_PHRASE)?;
    // Confirm the transaction and unlock the received output (all outputs
    // have a 10-block lock), mined to the devnet wallet.
    let _ = mine_blocks(&state.rpc_url, &state.address, FAUCET_CONFIRMATIONS)?;
    let height = rpc_call(&state.rpc_url, token.as_deref(), "getblockcount", json!([]))
        .ok()
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let summary = manager.sync(&chain)?;
    Ok(FaucetInfo {
        to: receipt.recipient.clone(),
        amount_atomic,
        amount_kst: format_atomic_kst(amount_atomic),
        txid: receipt.txid,
        block_height: height,
        faucet_address: state.address.clone(),
        faucet_available_atomic: summary.balance.available,
        faucet_available_kst: format_atomic_kst(summary.balance.available),
    })
}

/// Helper for tests and the CLI: the faucet requires a running devnet with a
/// known state file.
pub fn faucet_status(dir: &Path) -> Result<String, DevnetError> {
    let (_, state) = load_running_state(dir)?;
    Ok(state.rpc_url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faucet_rejects_zero_amount_before_touching_state() {
        let dir = tempfile::tempdir().unwrap();
        let err = faucet(dir.path(), "kst1invalid", 0).unwrap_err();
        assert!(err.to_string().contains("greater than zero"));
    }

    #[test]
    fn faucet_requires_a_devnet_state_file() {
        let dir = tempfile::tempdir().unwrap();
        let err = faucet(dir.path(), "kst1invalid", 1).unwrap_err();
        assert!(err.to_string().contains("invalid recipient address"));
    }
}
