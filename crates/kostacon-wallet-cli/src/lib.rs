//! KoStacon Wallet CLI (v0.5.0): command-line and REPL frontend on top of the
//! shared `kostacon-wallet-core` crate.
//!
//! * Non-interactive commands are scriptable and support `--json`, environment
//!   password sources and explicit confirmation flags.
//! * Running without a subcommand starts the REPL, including a first-run
//!   onboarding wizard when the data directory has no wallets.
//! * No private key, seed phrase or password is ever passed as a command-line
//!   argument by this tool; secrets come from prompts, files or environment
//!   variables. Seed export additionally requires password re-entry and the
//!   explicit phrase `SHOW SEED`.

#![forbid(unsafe_code)]

pub mod args;
pub mod commands;
pub mod context;
pub mod output;
pub mod repl;

pub use args::Cli;
use args::Commands;
use clap::Parser;
use context::Context;

/// Run a parsed CLI invocation. Returns a user-facing error string on failure.
/// The caller (main or tests) chooses the exit code.
pub fn run(mut cli: Cli) -> Result<(), String> {
    let command = cli.command.take().unwrap_or(Commands::Repl);
    let is_repl = matches!(&command, Commands::Repl);
    let mut ctx = Context::bootstrap(&cli)?;
    if !is_repl {
        ctx.print_banner();
    }
    commands::execute(&mut ctx, command)?;
    if !is_repl {
        ctx.manager.lock();
    }
    Ok(())
}

/// Parse process arguments and run. This is the entry point used by `main` and
/// by tests that want to exercise clap parsing without spawning a process.
pub fn run_from<I, T>(args: I) -> Result<(), String>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let cli = Cli::try_parse_from(args).map_err(|e| e.to_string())?;
    run(cli)
}

/// Convenience entry point for `main`: prints the error to stderr and returns
/// the process exit code (0 success, 1 failure, 2 clap usage error).
pub fn main_entry() -> i32 {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            let code = err.exit_code();
            let _ = err.print();
            return code;
        }
    };
    match run(cli) {
        Ok(()) => 0,
        Err(message) => {
            eprintln!("error: {message}");
            1
        }
    }
}
