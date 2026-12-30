//! Thin terminal loop around the headless [`App`].
//!
//! Uses `console` for key reading, size detection and safe Windows/Unix output
//! handling, and a small amount of ANSI for the alternate screen, cursor
//! visibility and frame cursor-home. No `unsafe` code is used. Terminal state is
//! restored on normal exit and best-effort on panic via a panic hook plus the
//! `Drop` implementation of [`TerminalGuard`].
#![forbid(unsafe_code)]

use crate::app::{App, AppOptions};
use crate::cli::{self, CliAction, CliOptions};
use console::Term;
use kostacon_wallet_core::{RpcChainClient, WalletManager};
use std::io::Write;
use std::process::ExitCode;
use std::sync::Once;

/// Entry point used by `main.rs`; returns a process exit code.
pub fn main_with_args(args: Vec<String>) -> ExitCode {
    match cli::parse_args(args) {
        Ok(CliAction::Help) => {
            print!("{}", cli::help_text());
            ExitCode::SUCCESS
        }
        Ok(CliAction::Version) => {
            println!("{}", cli::VERSION_LINE);
            ExitCode::SUCCESS
        }
        Ok(CliAction::Run(options)) => match run(options) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("error: {message}");
                ExitCode::from(1)
            }
        },
        Err(message) => {
            eprintln!("error: {message}\n");
            eprintln!("{}", cli::help_text());
            ExitCode::from(2)
        }
    }
}

struct TerminalGuard {
    term: Term,
}

impl TerminalGuard {
    fn enter() -> std::io::Result<Self> {
        let term = Term::stdout();
        // Alternate screen, hidden cursor, clear, cursor home.
        term.write_str("\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H")?;
        term.flush()?;
        Ok(Self { term })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        // Leave the alternate screen, show the cursor and reset attributes.
        let _ = self.term.write_str("\x1b[0m\x1b[?25h\x1b[?1049l");
        let _ = self.term.flush();
    }
}

static PANIC_HOOK: Once = Once::new();
const RESTORE_SEQUENCE: &[u8] = b"\x1b[0m\x1b[?25h\x1b[?1049l";

fn install_panic_hook() {
    PANIC_HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // Best effort on panic: leave the alternate screen through the
            // panic hook (stderr is not the TUI terminal only in redirected
            // setups, where these bytes are harmless).
            let mut stderr = std::io::stderr();
            let _ = stderr.write_all(RESTORE_SEQUENCE);
            let _ = stderr.flush();
            previous(info);
        }));
    });
}

fn run(options: CliOptions) -> Result<(), String> {
    let home = match &options.home {
        Some(path) => path.clone(),
        None => cli::default_home()?,
    };
    let mgr = WalletManager::open(&home)
        .map_err(|err| format!("cannot open data directory {}: {err}", home.display()))?;

    // `--node` overrides the persisted URL for this run only. The token is
    // never stored: the environment variable takes precedence over the flag.
    let node_url = options
        .node
        .clone()
        .unwrap_or_else(|| mgr.settings().node_url.clone());
    let env_token = std::env::var("KOSTACON_RPC_TOKEN").ok();
    let token = cli::resolve_rpc_token(options.rpc_token.clone(), env_token);
    let client = RpcChainClient::new(&node_url, token.clone())
        .map_err(|err| format!("invalid node configuration: {err}"))?;
    let no_color = options.no_color || cli::no_color_from_env();

    let app_options = AppOptions {
        node_override: options.node.clone(),
        color_override: no_color.then_some(false),
        rpc_token: token,
        rpc_rebuild_enabled: true,
    };
    let app = App::with_options(mgr, Box::new(client), app_options);
    event_loop(app)
}

fn event_loop(mut app: App) -> Result<(), String> {
    let term = Term::stdout();
    if !term.is_term() {
        return Err(
            "the interactive wallet needs a terminal; run it directly in a terminal window (see --help)"
                .to_string(),
        );
    }
    install_panic_hook();
    let guard =
        TerminalGuard::enter().map_err(|err| format!("cannot initialise the terminal: {err}"))?;

    loop {
        // Auto-lock and deferred sync work. When a sync is pending we draw the
        // "syncing" frame first (below) and run the blocking node calls after.
        if !app.sync_pending() {
            app.tick();
        }
        if app.quit_requested() {
            break;
        }
        let (width, height) = term.size();
        let frame = app.render(width.max(1), height.max(1));
        let output = format!("\x1b[H{}\x1b[0m", frame.replace('\n', "\r\n"));
        term.write_str(&output)
            .map_err(|err| format!("cannot write to the terminal: {err}"))?;
        term.flush()
            .map_err(|err| format!("cannot flush the terminal: {err}"))?;

        if app.sync_pending() {
            // The syncing status is now on screen; perform the blocking sync
            // and redraw the result.
            app.tick();
            continue;
        }

        match term.read_key() {
            Ok(key) => app.on_key(key),
            Err(err) => {
                drop(guard);
                return Err(format!("cannot read from the terminal: {err}"));
            }
        }
    }
    drop(guard);
    Ok(())
}
