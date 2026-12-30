#![forbid(unsafe_code)]
//! # KoStacon Wallet TUI (v0.5.1)
//!
//! A dependency-light terminal wallet built on the shared `kostacon-wallet-core`
//! engine. The interface is drawn with a small console/ANSI cell renderer (see
//! [`render`]) rather than a full TUI framework. [`App`] is a headless state
//! machine: a real terminal loop in [`run`] is a thin wrapper around it, while
//! tests drive the same key handling and frame rendering without a TTY.
//!
//! * [`App::on_key`] handles keyboard input, including Unicode character entry.
//! * [`App::render`] returns one ANSI frame of the requested size.
//! * [`App::tick`] performs deferred sync work after the "syncing" frame has
//!   been drawn.
//! * [`App::screen`], [`App::status`] and the other headless helpers expose the
//!   state needed by integration tests.
//!
//! Secrets (passwords, seed phrases, backup passwords) are held only in
//! zeroizing buffers, masked in rendered frames and redacted from `Debug`.
//! The TUI makes no network calls other than JSON-RPC to the configured node.

pub mod app;
pub mod cli;
pub mod input;
pub mod render;
pub mod run;
pub mod theme;

pub use app::{
    App, AppOptions, HistoryFilter, HistoryRow, OnboardingStep, Screen, SendStage, SCREEN_COUNT,
    SEED_ACK_PHRASE,
};
pub use cli::{parse_args, CliAction, CliOptions};
pub use input::{Form, FormEvent, TextField};
pub use render::{render_screen, strip_ansi, Color, Line, Row, Span, Style};
pub use theme::Palette;

/// Software version of the TUI crate (not the protocol version).
pub const TUI_VERSION: &str = env!("CARGO_PKG_VERSION");
