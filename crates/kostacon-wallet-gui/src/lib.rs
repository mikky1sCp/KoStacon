//! KoStacon Wallet GUI - the v0.5.1 desktop-style wallet UI for the shared
//! `kostacon-wallet-core` engine, delivered as a **local web GUI (loopback)**.
//!
//! The requested native toolkits (egui/Tauri/Leptos) are not available in the
//! offline build environment, so this crate runs a small `std::net` HTTP server
//! bound to `127.0.0.1` only and serves an embedded single-page application
//! from memory. The system browser is just the presentation layer: every key
//! derivation, transaction build and signature happens in-process through
//! [`GuiServer`] and wallet-core.
//!
//! Security model in one paragraph: the server binds IPv4 loopback on an
//! ephemeral port, mints a fresh 256-bit session token per process, requires
//! that token on every `/api/*` request (constant-time compare), validates the
//! `Host` header against `127.0.0.1:<port>` / `localhost:<port>`, rejects
//! cross-origin state-changing requests, sends a strict CSP plus
//! `Cache-Control: no-store` and never emits CORS headers. Nothing is written
//! to logs. See `README.md` and `API.md` in this crate for the full contract.
//!
//! ```no_run
//! use kostacon_wallet_gui::{GuiConfig, GuiServer};
//!
//! let server = GuiServer::start(&GuiConfig::default())?;
//! println!("Open {}", server.url());
//! # Ok::<(), kostacon_wallet_core::WalletError>(())
//! ```

#![forbid(unsafe_code)]

mod guard;
mod http;
mod server;

pub use server::{GuiConfig, GuiServer};

use std::process::{Command, Stdio};

/// Best-effort attempt to open `url` in the user's default browser.
///
/// The URL is always printed to stdout by the binary as well, so a failure to
/// launch a browser is never fatal. Child process errors are intentionally
/// ignored and detached from this process (no wait).
pub fn open_in_browser(url: &str) {
    let (program, args) = browser_command(url, std::env::consts::OS);
    let _ = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Platform browser launcher arguments. Kept separate from the spawn so the
/// command shapes are unit-testable on every host.
fn browser_command(url: &str, os: &str) -> (&'static str, Vec<String>) {
    match os {
        "windows" => (
            "cmd",
            vec![
                "/C".to_string(),
                "start".to_string(),
                String::new(),
                url.to_string(),
            ],
        ),
        "macos" => ("open", vec![url.to_string()]),
        _ => ("xdg-open", vec![url.to_string()]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_commands_cover_windows_macos_and_linux() {
        let url = "http://127.0.0.1:43210/";
        let (program, args) = browser_command(url, "windows");
        assert_eq!(program, "cmd");
        // `start "" <url>`: the empty string is the window title so the URL is
        // not mistaken for one by cmd's `start` builtin.
        assert_eq!(args, vec!["/C", "start", "", url]);

        let (program, args) = browser_command(url, "macos");
        assert_eq!(program, "open");
        assert_eq!(args, vec![url]);

        for os in ["linux", "freebsd", "android"] {
            let (program, args) = browser_command(url, os);
            assert_eq!(program, "xdg-open");
            assert_eq!(args, vec![url]);
        }
    }
}
