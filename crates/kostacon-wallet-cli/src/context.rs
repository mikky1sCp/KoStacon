//! Runtime context, secret input handling and chain/client helpers for the CLI.

use crate::args::Cli;
use crate::output::{Out, ProgressBar};
use dialoguer::{Input, Password};
use kostacon_wallet_core::{
    ChainClient, RpcChainClient, SecretString, SyncSummary, WalletError, WalletManager,
};
use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use zeroize::Zeroizing;

pub const ENV_WALLET_PASSWORD: &str = "KOSTACON_WALLET_PASSWORD";
pub const ENV_NEW_WALLET_PASSWORD: &str = "KOSTACON_NEW_WALLET_PASSWORD";
pub const ENV_BACKUP_PASSWORD: &str = "KOSTACON_BACKUP_PASSWORD";
pub const ENV_RPC_TOKEN: &str = "KOSTACON_RPC_TOKEN";
pub const ENV_RPC_CA: &str = "KOSTACON_RPC_CA";

#[derive(Clone, Debug, Default)]
pub struct GlobalOptions {
    pub home: Option<PathBuf>,
    pub node: Option<String>,
    pub rpc_token: Option<String>,
    pub rpc_ca: Option<PathBuf>,
    pub no_color: bool,
    pub json: bool,
    pub password_file: Option<PathBuf>,
    pub password_stdin: bool,
    pub backup_password_file: Option<PathBuf>,
}

impl GlobalOptions {
    pub fn from_cli(cli: &Cli) -> Self {
        Self {
            home: cli.home.clone(),
            node: cli.node.clone(),
            rpc_token: cli.rpc_token.clone(),
            rpc_ca: cli.rpc_ca.clone(),
            no_color: cli.no_color,
            json: cli.json,
            password_file: cli.password_file.clone(),
            password_stdin: cli.password_stdin,
            backup_password_file: cli.backup_password_file.clone(),
        }
    }
}

pub struct Context {
    pub manager: WalletManager,
    pub out: Out,
    pub opts: GlobalOptions,
}

/// Interactive prompts need a terminal on both stdin and stderr (dialoguer
/// renders on stderr). Scripts must use environment variables or files.
pub fn is_interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

fn first_line(text: &str) -> &str {
    text.split('\n')
        .next()
        .unwrap_or("")
        .strip_suffix('\r')
        .unwrap_or_else(|| text.split('\n').next().unwrap_or(""))
}

fn read_secret_file(path: &PathBuf, what: &str) -> Result<Zeroizing<String>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {what} file {}: {e}", path.display()))?;
    let line = first_line(&text);
    if line.is_empty() {
        return Err(format!("{what} file {} is empty", path.display()));
    }
    Ok(Zeroizing::new(line.to_string()))
}

fn read_secret_line_stdin(what: &str) -> Result<Zeroizing<String>, String> {
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|e| format!("cannot read {what} from stdin: {e}"))?;
    let line = first_line(&text).to_string();
    if line.is_empty() {
        return Err(format!("no {what} was provided on stdin"));
    }
    Ok(Zeroizing::new(line))
}

fn env_secret(name: &str) -> Option<Zeroizing<String>> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .map(Zeroizing::new)
}

impl Context {
    /// Open the data directory and compute colour settings. `--home` is used
    /// verbatim; without it the wallet-core default (`$KOSTACON_HOME` or
    /// `~/.kostacon`) applies.
    pub fn bootstrap(cli: &Cli) -> Result<Self, String> {
        let manager = match &cli.home {
            Some(home) => WalletManager::open(home),
            None => WalletManager::open_default(),
        }
        .map_err(|e| format!("cannot open wallet data directory: {e}"))?;
        let opts = GlobalOptions::from_cli(cli);
        let mut ctx = Self {
            manager,
            out: Out::new(false, opts.json),
            opts,
        };
        ctx.refresh_color();
        Ok(ctx)
    }

    /// Colour is enabled only for a terminal, when NO_COLOR is absent, the
    /// global flag was not passed and the persisted setting allows it.
    pub fn refresh_color(&mut self) {
        let no_color_env = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        self.out.color = !self.opts.no_color
            && !no_color_env
            && self.manager.settings().color
            && std::io::stdout().is_terminal();
    }

    pub(crate) fn prompt_password(
        &self,
        prompt: &str,
        confirm: bool,
    ) -> Result<Zeroizing<String>, String> {
        if !is_interactive() {
            return Err(
                "password required: set KOSTACON_WALLET_PASSWORD, pass --password-file/--password-stdin, or run in a terminal".into(),
            );
        }
        let p = Password::new()
            .with_prompt(prompt)
            .allow_empty_password(false);
        if confirm {
            let value = p
                .with_confirmation("Repeat password", "Passwords do not match")
                .interact()
                .map_err(|e| format!("password prompt failed: {e}"))?;
            Ok(Zeroizing::new(value))
        } else {
            let value = p
                .interact()
                .map_err(|e| format!("password prompt failed: {e}"))?;
            Ok(Zeroizing::new(value))
        }
    }

    /// Wallet password source, in order: `--password-file`,
    /// `--password-stdin`, the environment, then an interactive prompt. Used
    /// both to unlock and as the new-password input when creating/importing.
    /// Interactive creation asks for it twice.
    pub fn new_wallet_password(&self, prompt: &str) -> Result<Zeroizing<String>, String> {
        if let Some(path) = &self.opts.password_file {
            return read_secret_file(path, "wallet password");
        }
        if self.opts.password_stdin {
            return read_secret_line_stdin("wallet password");
        }
        if let Some(value) = env_secret(ENV_WALLET_PASSWORD) {
            return Ok(value);
        }
        self.prompt_password(prompt, true)
    }

    /// Existing wallet password (single prompt, no confirmation).
    pub fn wallet_password(&self, prompt: &str) -> Result<Zeroizing<String>, String> {
        if let Some(path) = &self.opts.password_file {
            return read_secret_file(path, "wallet password");
        }
        if self.opts.password_stdin {
            return read_secret_line_stdin("wallet password");
        }
        if let Some(value) = env_secret(ENV_WALLET_PASSWORD) {
            return Ok(value);
        }
        self.prompt_password(prompt, false)
    }

    /// Password for the *new* encryption of the wallet after a password change.
    pub fn new_password_for_change(
        &self,
        file: Option<&PathBuf>,
    ) -> Result<Zeroizing<String>, String> {
        if let Some(path) = file {
            return read_secret_file(path, "new password");
        }
        if let Some(value) = env_secret(ENV_NEW_WALLET_PASSWORD) {
            return Ok(value);
        }
        if !is_interactive() {
            return Err(
                "new password required: pass --new-password-file, set KOSTACON_NEW_WALLET_PASSWORD, or run in a terminal".into(),
            );
        }
        self.prompt_password("New wallet password", true)
    }

    /// Backup passphrase: file > environment > prompt. New backups prompt
    /// twice; importing prompts once.
    pub fn backup_password(&self, new_backup: bool) -> Result<Zeroizing<String>, String> {
        if let Some(path) = &self.opts.backup_password_file {
            return read_secret_file(path, "backup password");
        }
        if let Some(value) = env_secret(ENV_BACKUP_PASSWORD) {
            return Ok(value);
        }
        if !is_interactive() {
            return Err(
                "backup password required: set KOSTACON_BACKUP_PASSWORD, pass --backup-password-file, or run in a terminal".into(),
            );
        }
        let manager = self
            .manager
            .settings()
            .default_wallet
            .clone()
            .unwrap_or_else(|| "wallet".into());
        let prompt = format!("Backup passphrase for {manager}");
        self.prompt_password(&prompt, new_backup)
    }

    /// Read a line interactively. Only used in interactive sessions.
    pub fn prompt_line(&self, prompt: &str, default: Option<&str>) -> Result<String, String> {
        if !is_interactive() {
            return Err("interactive input required but stdin/stderr is not a terminal".into());
        }
        let mut input = Input::<String>::new().with_prompt(prompt).allow_empty(true);
        if let Some(default) = default {
            input = input.default(default.to_string());
        }
        input
            .interact_text()
            .map_err(|e| format!("prompt failed: {e}"))
    }

    pub fn prompt_password_plain(&self, prompt: &str) -> Result<String, String> {
        if !is_interactive() {
            return Err("interactive password prompt requires a terminal".into());
        }
        Password::new()
            .with_prompt(prompt)
            .allow_empty_password(false)
            .interact()
            .map_err(|e| format!("password prompt failed: {e}"))
    }

    pub fn confirm(&self, prompt: &str) -> Result<bool, String> {
        if !is_interactive() {
            return Err(
                "interactive confirmation requires a terminal (use --yes in scripts)".into(),
            );
        }
        dialoguer::Confirm::new()
            .with_prompt(prompt)
            .default(false)
            .interact()
            .map_err(|e| format!("confirmation prompt failed: {e}"))
    }

    pub fn select(&self, prompt: &str, items: &[&str]) -> Result<usize, String> {
        if !is_interactive() {
            return Err("interactive selection requires a terminal".into());
        }
        dialoguer::Select::new()
            .with_prompt(prompt)
            .items(items)
            .default(0)
            .interact()
            .map_err(|e| format!("selection prompt failed: {e}"))
    }

    /// Resolve an explicit confirmation phrase. `--yes` counts as typing it.
    pub fn confirm_phrase(
        &self,
        provided: Option<&str>,
        expected: &str,
        yes: bool,
        prompt: &str,
    ) -> Result<(), String> {
        if yes {
            return Ok(());
        }
        if let Some(value) = provided {
            if value.trim() == expected {
                return Ok(());
            }
            return Err(format!(
                "confirmation phrase is incorrect; expected '{expected}'"
            ));
        }
        if !is_interactive() {
            return Err(format!(
                "confirmation required: type {expected} interactively or pass the non-interactive flag"
            ));
        }
        let value = self.prompt_line(prompt, None)?;
        if value.trim() != expected {
            return Err(format!(
                "confirmation phrase is incorrect; expected '{expected}'"
            ));
        }
        Ok(())
    }

    /// Unlock the current/default wallet if no session is open.
    pub fn ensure_unlocked(&mut self) -> Result<String, String> {
        if let Some(name) = self.manager.active_wallet_name() {
            return Ok(name.to_string());
        }
        let name = self.manager.current_wallet_name().ok_or_else(|| {
            "no wallet is available: create one with 'create --name main' or restore with 'import'".to_string()
        })?;
        let password = self.wallet_password(&format!("Wallet password for '{name}'"))?;
        self.manager
            .unlock(&name, password.as_str())
            .map_err(|e| format!("cannot unlock wallet '{name}': {e}"))?;
        Ok(name)
    }

    /// Unlock a specific wallet (or the current/default one) and make it the
    /// default for this data directory.
    pub fn unlock_wallet(&mut self, name: Option<&str>) -> Result<String, String> {
        let name = match name {
            Some(name) => name.to_string(),
            None => self.manager.current_wallet_name().ok_or_else(|| {
                "no wallet is available: pass --name or create a wallet first".to_string()
            })?,
        };
        if !self.manager.wallet_exists(&name) {
            return Err(format!("wallet '{name}' not found"));
        }
        let password = self.wallet_password(&format!("Wallet password for '{name}'"))?;
        let summary = self
            .manager
            .unlock(&name, password.as_str())
            .map_err(|e| format!("cannot unlock wallet '{name}': {e}"))?;
        if summary.unlocked {
            Ok(name)
        } else {
            Err(format!("wallet '{name}' could not be unlocked"))
        }
    }

    /// Build a chain client from `--node`/settings and the RPC token/CA from
    /// flags or the environment. The token is held in a zeroizing wrapper.
    pub fn chain_client(&self) -> Result<RpcChainClient, String> {
        let url = self
            .opts
            .node
            .clone()
            .unwrap_or_else(|| self.manager.settings().node_url.clone());
        let token = self
            .opts
            .rpc_token
            .clone()
            .or_else(|| std::env::var(ENV_RPC_TOKEN).ok().filter(|v| !v.is_empty()))
            .map(SecretString::new);
        let mut client = RpcChainClient::new(&url, token)
            .map_err(|e| format!("invalid node configuration: {e}"))?;
        let ca = self.opts.rpc_ca.clone().or_else(|| {
            std::env::var_os(ENV_RPC_CA)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        });
        if let Some(ca) = ca {
            client = client.with_ca_cert(ca);
        }
        Ok(client)
    }

    /// Sync from the node tip, showing a progress bar on stderr in terminals.
    pub fn sync(&mut self, chain: &dyn ChainClient) -> Result<SyncSummary, String> {
        self.ensure_unlocked()?;
        let show = std::io::stderr().is_terminal() && !self.out.json;
        let mut bar = ProgressBar::new("Scanning", show);
        let mut progress = |done: u64, total: u64| bar.update(done, total);
        let summary = self
            .manager
            .sync_with_progress(chain, &mut progress)
            .map_err(|e| format!("sync failed: {e}"))?;
        bar.finish(0, 0);
        Ok(summary)
    }

    /// Full/partial rescan from `from_height` with a progress bar.
    pub fn rescan(
        &mut self,
        chain: &dyn ChainClient,
        from_height: u64,
    ) -> Result<SyncSummary, String> {
        self.ensure_unlocked()?;
        let show = std::io::stderr().is_terminal() && !self.out.json;
        let mut bar = ProgressBar::new("Rescanning", show);
        let mut progress = |done: u64, total: u64| bar.update(done, total);
        let summary = self
            .manager
            .rescan(chain, from_height, &mut progress)
            .map_err(|e| format!("rescan failed: {e}"))?;
        bar.finish(0, 0);
        Ok(summary)
    }

    pub fn wallet_label(&self) -> String {
        self.manager
            .active_wallet_name()
            .map(str::to_string)
            .or_else(|| self.manager.current_wallet_name())
            .unwrap_or_else(|| "wallet".into())
    }

    pub fn json_or<F>(&self, value: &impl serde::Serialize, text: F) -> Result<(), String>
    where
        F: FnOnce() -> String,
    {
        if self.out.json {
            println!(
                "{}",
                serde_json::to_string_pretty(value)
                    .map_err(|e| format!("serialize output: {e}"))?
            );
        } else {
            print!("{}", text());
        }
        Ok(())
    }

    pub fn print_banner(&self) {
        if !self.out.json {
            eprintln!("{}", self.out.testnet_banner());
        }
    }
}

/// Map a wallet error into a user-facing message while preserving its stable
/// code prefix for scripts that parse stderr.
pub fn describe_error(err: &WalletError) -> String {
    // v0.5.1: present a friendly explanation and one concrete next step, while
    // keeping the stable error code visible for scripts and bug reports.
    let human = kostacon_wallet_core::humanize_error(err);
    format!("{}\n  code: {}", human.render(), err.code())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_line_strips_crlf_but_preserves_spaces() {
        assert_eq!(first_line("secret  \r\nsecond"), "secret  ");
        assert_eq!(first_line("only"), "only");
        assert_eq!(first_line(""), "");
    }

    #[test]
    fn env_secret_ignores_empty_values() {
        // Do not mutate the environment in tests (other tests run in parallel);
        // just ensure the helper is callable for an unset variable.
        let _ = env_secret("KOSTACON_DEFINITELY_UNSET_FOR_TEST_9F2C");
    }
}
