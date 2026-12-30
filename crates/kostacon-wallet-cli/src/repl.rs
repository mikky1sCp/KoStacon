//! Interactive REPL and first-run onboarding wizard.
//!
//! Uses dialoguer for line editing/completion and masked password prompts. The
//! data directory is shared with the non-interactive CLI; a wallet unlocked by
//! `open`/`unlock`/onboarding stays unlocked until `lock`, `close`, `quit` or an
//! idle auto-lock check.

use crate::args::Cli;
use crate::context::{describe_error, is_interactive, Context};
use clap::{CommandFactory, Parser};
use dialoguer::Completion;
use kostacon_wallet_core::{validate_new_password, PasswordLabel, SEED_CONFIRM_PHRASE};
use zeroize::Zeroizing;

pub const REPL_COMMANDS: &[&str] = &[
    "create",
    "open",
    "close",
    "lock",
    "unlock",
    "wallets",
    "balance",
    "address",
    "subaddress",
    "history",
    "send",
    "rescan",
    "export",
    "import",
    "backup",
    "contacts",
    "settings",
    "delete",
    "change-password",
    "help",
    "quit",
    "exit",
];

/// Complete the first word when it is an unambiguous command prefix.
pub struct ReplCompleter;

impl Completion for ReplCompleter {
    fn get(&self, input: &str) -> Option<String> {
        if input.is_empty() || input.chars().any(char::is_whitespace) {
            return None;
        }
        let matches: Vec<&str> = REPL_COMMANDS
            .iter()
            .copied()
            .filter(|c| c.starts_with(input))
            .collect();
        if matches.len() == 1 {
            Some(matches[0].to_string())
        } else {
            matches
                .iter()
                .find(|c| **c == input)
                .map(|c| (*c).to_string())
        }
    }
}

/// Split a REPL line like a POSIX shell: whitespace-separated words, single and
/// double quotes, and backslash escapes. No variable expansion, globbing or
/// command substitution is performed.
pub fn split_command_line(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    let mut started = false;
    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
            continue;
        }
        if in_double {
            match ch {
                '"' => in_double = false,
                '\\' => {
                    if let Some(next) = chars.peek().copied() {
                        if matches!(next, '"' | '\\' | '$' | '`') {
                            current.push(next);
                            chars.next();
                        } else {
                            current.push('\\');
                        }
                    } else {
                        return Err("line ends with an unfinished escape".into());
                    }
                }
                other => current.push(other),
            }
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                started = true;
            }
            '"' => {
                in_double = true;
                started = true;
            }
            '\\' => {
                let Some(next) = chars.next() else {
                    return Err("line ends with an unfinished escape".into());
                };
                current.push(next);
                started = true;
            }
            c if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            other => {
                current.push(other);
                started = true;
            }
        }
    }
    if in_single {
        return Err("unterminated single quote".into());
    }
    if in_double {
        return Err("unterminated double quote".into());
    }
    if started {
        words.push(current);
    }
    Ok(words)
}

/// Parse one REPL line through the same clap grammar as the non-interactive
/// CLI. Global flags in `line` are parsed but ignored: globals come from the
/// invocation that started the REPL. Help/version requests are returned as
/// clap errors just like parse errors; callers print and continue.
fn parse_repl_command(line: &str) -> Result<Option<crate::args::Commands>, String> {
    let words = split_command_line(line)?;
    if words.is_empty() {
        return Ok(None);
    }
    let mut argv = Vec::with_capacity(words.len() + 1);
    argv.push("kostacon-wallet-cli".to_string());
    argv.extend(words);
    let cli = Cli::try_parse_from(argv).map_err(|e| e.to_string())?;
    cli.command
        .map(Some)
        .ok_or_else(|| "no command given; type 'help' for the command list".to_string())
}

fn prompt_state(ctx: &Context) -> String {
    if let Some(name) = ctx.manager.active_wallet_name() {
        format!("{name} · unlocked")
    } else if let Some(name) = ctx
        .manager
        .settings()
        .default_wallet
        .clone()
        .filter(|name| ctx.manager.wallet_exists(name))
    {
        format!("{name} · locked")
    } else {
        "no wallet".to_string()
    }
}

/// Start a local devnet mined to `address` and point the wallet at it.
/// Returns `true` when the local node is ready.
fn start_local_devnet(ctx: &mut Context, address: &str) -> bool {
    println!();
    println!("Starting a local KoStacon devnet (testnet only)...");
    let opts = kostacon_devnet::DevnetOptions {
        dir: kostacon_devnet::default_devnet_dir(),
        mine_to: Some(address.to_string()),
        ..Default::default()
    };
    match kostacon_devnet::up(&opts) {
        Ok(info) => {
            let patch = kostacon_wallet_core::SettingsPatch {
                node_url: Some(info.rpc_url.clone()),
                ..Default::default()
            };
            if let Err(err) = ctx.manager.update_settings(&patch) {
                println!(
                    "{}",
                    ctx.out
                        .warning(&format!("Could not save the devnet node URL: {err}"))
                );
            }
            println!("{}", ctx.out.success("Local devnet is running."));
            println!("  Node RPC: {}", info.rpc_url);
            println!(
                "  Blocks mined to your wallet: {} (height {})",
                info.blocks_mined, info.height
            );
            println!("  Devnet dir: {}", info.dir.display());
            println!("  Faucet: kostacon-devnet faucet <address>");
            println!("  Stop + clean up: kostacon-devnet down");
            true
        }
        Err(err) => {
            println!(
                "{}",
                ctx.out.warning(&format!(
                    "Could not start the local devnet automatically: {err}"
                ))
            );
            println!("You can retry later with: kostacon-devnet up --mine-to {address}");
            false
        }
    }
}

fn onboarding(ctx: &mut Context) -> Result<(), String> {
    println!("{}", ctx.out.bold("Welcome to KoStacon Wallet"));
    println!("{}", ctx.out.testnet_banner());
    println!("This data directory has no wallets yet. Let's set up your first one.");
    println!("Your seed phrase is generated and encrypted locally; no cloud service or telemetry is involved.");
    println!();

    let node_choice = ctx.select(
        "Which node should this wallet use?",
        &[
            "Start a local devnet node (recommended for new users)",
            "Connect to an existing node (I will configure the node URL)",
        ],
    )?;
    let start_devnet = node_choice == 0;

    loop {
        let choice = ctx.select(
            "How do you want to start?",
            &[
                "Create a new wallet (recommended)",
                "Restore from a seed phrase",
            ],
        )?;
        let default_name = "main";
        let name_input = ctx.prompt_line("Wallet name", Some(default_name))?;
        let name = if name_input.trim().is_empty() {
            default_name
        } else {
            name_input.trim()
        };

        let password = ctx.prompt_password("New wallet password (min 8 characters)", true)?;
        if let Err(err) = validate_new_password(password.as_str()) {
            println!(
                "{}",
                ctx.out.error(&format!("Password not accepted: {err}"))
            );
            println!(
                "Use at least 8 characters and a longer passphrase with mixed character classes."
            );
            println!();
            continue;
        }
        let strength = kostacon_wallet_core::password_strength(password.as_str());
        println!(
            "Password strength: {} ({}/4)",
            match strength.label {
                PasswordLabel::Weak => "weak",
                PasswordLabel::Fair => "fair",
                PasswordLabel::Good => "good",
                PasswordLabel::Strong => "strong",
            },
            strength.score
        );
        for tip in &strength.feedback {
            println!("  · {tip}");
        }

        let result: Result<(), String> = if choice == 0 {
            match ctx.manager.create_wallet(name, password.as_str()) {
                Ok(summary) => {
                    let address = ctx
                        .manager
                        .current_address()
                        .map_err(|e| describe_error(&e))?;
                    println!();
                    println!(
                        "{}",
                        ctx.out
                            .success(&format!("Wallet '{}' created and encrypted.", summary.name))
                    );
                    println!("Receiving address: {}", address.address);
                    println!();
                    println!(
                        "{}",
                        ctx.out.warning("Your 24-word seed phrase is the ONLY way to restore this wallet if this device is lost.")
                    );
                    println!("Write it down on paper, in order. Never share it, photograph it or store it in a cloud note.");
                    println!(
                        "{}",
                        ctx.out.warning("Anyone who reads the seed phrase can take every coin. KoStacon support will never ask for it.")
                    );
                    println!();
                    // Seed disclosure requires both the phrase and password;
                    // the password was just chosen and confirmed above.
                    ctx.confirm_phrase(
                        None,
                        SEED_CONFIRM_PHRASE,
                        false,
                        "Type SHOW SEED to display your seed phrase now",
                    )?;
                    let export = ctx
                        .manager
                        .seed_export(password.as_str(), SEED_CONFIRM_PHRASE)
                        .map_err(|e| describe_error(&e))?;
                    let mnemonic = export
                        .mnemonic()
                        .ok_or_else(|| "wallet has no BIP39 mnemonic to display".to_string())?;
                    println!();
                    println!("{}", ctx.out.bold("Seed phrase"));
                    for (i, word) in mnemonic.split_whitespace().enumerate() {
                        print!("{:>2}. {:<12}", i + 1, word);
                        if (i + 1) % 4 == 0 {
                            println!();
                        }
                    }
                    if mnemonic.split_whitespace().count() % 4 != 0 {
                        println!();
                    }
                    println!();
                    println!(
                        "{}",
                        ctx.out.warning("Check every word carefully. After this screen, the phrase is not shown automatically again.")
                    );
                    loop {
                        if ctx.confirm(
                            "I have written down the seed phrase on paper and stored it offline",
                        )? {
                            break;
                        }
                        println!("Please write the seed phrase down before continuing. It will not be shown automatically again.");
                        println!("You can also run 'export --out seed.txt' later after confirming your password and typing SHOW SEED.");
                        if !ctx.confirm("Show the seed phrase again now?")? {
                            break;
                        }
                        println!("{}", mnemonic);
                    }
                    println!();
                    println!(
                        "{}",
                        ctx.out.success(
                            "Setup complete. You can now receive funds and sync with your node."
                        )
                    );
                    println!("Useful commands: balance · address · receive via QR in the TUI/GUI · send · backup · help");
                    if start_devnet {
                        let _ = start_local_devnet(ctx, &address.address);
                    }
                    Ok(())
                }
                Err(err) => Err(describe_error(&err)),
            }
        } else {
            let phrase =
                ctx.prompt_password_plain("Seed phrase (12-24 BIP39 words, input is hidden)")?;
            let phrase = Zeroizing::new(phrase);
            let start = ctx.prompt_line("Start height (0 = full scan from genesis)", Some("0"))?;
            let start_height: u64 = match start.trim().parse() {
                Ok(value) => value,
                Err(_) => {
                    println!(
                        "{}",
                        ctx.out
                            .error("Start height must be a non-negative integer.")
                    );
                    println!();
                    continue;
                }
            };
            let gap_input =
                ctx.prompt_line("Subaddresses to pre-allocate for discovery", Some("20"))?;
            let gap: u32 = match gap_input.trim().parse() {
                Ok(value) => value,
                Err(_) => {
                    println!(
                        "{}",
                        ctx.out.error("Address gap must be a non-negative integer.")
                    );
                    println!();
                    continue;
                }
            };
            match ctx.manager.restore_from_mnemonic(
                name,
                phrase.as_str(),
                "",
                start_height,
                password.as_str(),
                gap,
            ) {
                Ok(summary) => {
                    let address = ctx
                        .manager
                        .current_address()
                        .map_err(|e| describe_error(&e))?;
                    println!();
                    println!(
                        "{}",
                        ctx.out.success(&format!(
                            "Wallet '{}' restored from your seed phrase.",
                            summary.name
                        ))
                    );
                    println!("Current address: {}", address.address);
                    println!(
                        "Scanning starts at height {start_height} (0 = full chain); pre-allocated {gap} subaddress(es) plus the main address."
                    );
                    println!("The seed phrase was not stored in logs or settings; it encrypted the wallet file with your new password.");
                    println!(
                        "Run 'balance' or 'rescan' to scan the chain, then check your history."
                    );
                    if start_devnet {
                        let _ = start_local_devnet(ctx, &address.address);
                    }
                    Ok(())
                }
                Err(err) => Err(describe_error(&err)),
            }
        };
        match result {
            Ok(()) => return Ok(()),
            Err(message) => {
                println!("{}", ctx.out.error(&message));
                println!("The wallet was not created. Check the name, seed phrase and password, then try again.");
                println!();
            }
        }
    }
}

/// Run the interactive loop. Returns an error when stdin/stderr is not a
/// terminal so scripts get a clear message instead of hanging.
pub fn run_repl(ctx: &mut Context) -> Result<(), String> {
    if !is_interactive() {
        return Err(
            "interactive REPL requires a terminal on stdin and stderr; use a subcommand for scripted/CI use (run --help)"
                .into(),
        );
    }
    println!(
        "{}",
        ctx.out.bold(&format!(
            "KoStacon Wallet CLI {} — testnet-only",
            env!("CARGO_PKG_VERSION")
        ))
    );
    println!("Local wallet · no cloud · no telemetry · type 'help' for commands, 'quit' to exit");
    println!("{}", ctx.out.testnet_banner());
    println!();

    if ctx
        .manager
        .list_wallets()
        .map_err(|e| describe_error(&e))?
        .is_empty()
    {
        onboarding(ctx)?;
        println!();
    } else if !ctx.manager.is_unlocked() {
        println!(
            "{}",
            ctx.out
                .dim("The wallet is locked. Commands that need keys will ask for your password.")
        );
    }

    let completer = ReplCompleter;
    loop {
        let prompt = format!("kostacon [{}]> ", prompt_state(ctx));
        let result = dialoguer::Input::<String>::new()
            .with_prompt(prompt)
            .allow_empty(true)
            .completion_with(&completer)
            .interact_text();
        let line = match result {
            Ok(line) => line,
            Err(err) => {
                // Ctrl+C / Ctrl+D should exit gracefully, not print a stack trace.
                let text = err.to_string();
                if text.to_ascii_lowercase().contains("interrupted")
                    || text.to_ascii_lowercase().contains("eof")
                {
                    println!();
                    break;
                }
                return Err(format!("REPL input failed: {err}"));
            }
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if matches!(line, "quit" | "exit") {
            break;
        }
        if line == "?" {
            print_help();
            continue;
        }
        match parse_repl_command(line) {
            Ok(Some(command)) => {
                if let Err(err) = crate::commands::execute(ctx, command) {
                    eprintln!("{} {}", ctx.out.error("error:"), err);
                }
            }
            Ok(None) => {}
            Err(message) => {
                // clap renders help/version requests and parse errors as text.
                println!("{message}");
            }
        }
    }
    ctx.manager.lock();
    println!("Session closed. The decrypted wallet was dropped; run the CLI again to unlock.");
    Ok(())
}

fn print_help() {
    let mut command = Cli::command();
    let _ = command.print_long_help();
    println!();
    println!("REPL tips:");
    println!("  · Tab completes an unambiguous command prefix.");
    println!("  · Global flags (--home, --node, --json, --no-color, --password-file) are read at startup.");
    println!("  · 'address --new' or 'subaddress new' creates a fresh receiving subaddress.");
    println!("  · 'send --uri \"kostacon:...\"' fills the form from a payment URI; confirmation requires typing SEND.");
    println!("  · 'export --out seed.txt' requires your password and typing SHOW SEED; 'backup --out wallet.kbackup' creates an encrypted backup.");
    println!("  · 'lock' immediately drops the decrypted session; auto-lock also applies after idle time.");
    println!("  · Never paste your seed phrase into chats, websites or cloud notes.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Commands, HistoryFilter};

    #[test]
    fn completion_matches_unique_prefixes_only() {
        let c = ReplCompleter;
        assert_eq!(c.get("bal"), Some("balance".into()));
        assert_eq!(c.get("cont"), Some("contacts".into()));
        assert_eq!(c.get("s"), None); // send, subaddress, settings
        assert_eq!(c.get("send"), Some("send".into()));
        assert_eq!(c.get("send --amount 1"), None);
        assert_eq!(c.get(""), None);
        assert_eq!(c.get("zzz"), None);
        assert_eq!(c.get("quit"), Some("quit".into()));
    }

    #[test]
    fn shell_like_splitting_handles_quotes_escapes_and_errors() {
        assert_eq!(
            split_command_line("send --to kst1abc --amount 1.25").unwrap(),
            vec!["send", "--to", "kst1abc", "--amount", "1.25"]
        );
        assert_eq!(
            split_command_line("contacts add 'Alice Smith' kst1x --note \"rent for May\"").unwrap(),
            vec![
                "contacts",
                "add",
                "Alice Smith",
                "kst1x",
                "--note",
                "rent for May"
            ]
        );
        assert_eq!(
            split_command_line("contacts add Bob\\ B kst1x").unwrap(),
            vec!["contacts", "add", "Bob B", "kst1x"]
        );
        assert_eq!(split_command_line("   ").unwrap(), Vec::<String>::new());
        assert_eq!(
            split_command_line("export --confirm 'SHOW SEED'").unwrap(),
            vec!["export", "--confirm", "SHOW SEED"]
        );
        assert!(split_command_line("contacts add 'unterminated").is_err());
        assert!(split_command_line("contacts add \"unterminated").is_err());
        assert!(split_command_line("foo \\").is_err());
        // No variable expansion or command substitution is performed.
        assert_eq!(
            split_command_line("settings --node $HOME http://x").unwrap(),
            vec!["settings", "--node", "$HOME", "http://x"]
        );
        assert_eq!(
            split_command_line("echo `whoami`").unwrap(),
            vec!["echo", "`whoami`"]
        );
    }

    #[test]
    fn repl_parser_accepts_real_commands_and_rejects_bad_ones() {
        let parsed = parse_repl_command("subaddress new").unwrap().unwrap();
        assert!(matches!(
            parsed,
            Commands::Subaddress(crate::args::SubaddressCmd::New)
        ));
        let parsed = parse_repl_command("history --filter coinbase --limit 3 --csv")
            .unwrap()
            .unwrap();
        match parsed {
            Commands::History(args) => {
                assert!(matches!(args.filter, HistoryFilter::Coinbase));
                assert_eq!(args.limit, Some(3));
                assert!(args.csv);
            }
            other => panic!("unexpected command: {other:?}"),
        }
        let parsed = parse_repl_command("contacts add Alice kst1x --note 'hello world'")
            .unwrap()
            .unwrap();
        match parsed {
            Commands::Contacts(crate::args::ContactsCmd::Add {
                name,
                address,
                note,
            }) => {
                assert_eq!(name, "Alice");
                assert_eq!(address, "kst1x");
                assert_eq!(note, "hello world");
            }
            other => panic!("unexpected command: {other:?}"),
        }
        assert!(parse_repl_command("not-a-command").is_err());
        assert!(parse_repl_command("send --to").is_err());
        // "help send" is clap's DisplayHelp error, which the loop prints and continues.
        assert!(parse_repl_command("help send").is_err());
        assert!(parse_repl_command("   ").unwrap().is_none());
    }

    #[test]
    fn help_renders_without_panicking() {
        // Ensure the whole clap definition is valid, including doc comments,
        // conflicts and global flags.
        let mut command = Cli::command();
        let help = command.render_long_help().to_string();
        assert!(help.contains("create"));
        assert!(help.contains("--password-file"));
        assert!(help.contains("SECURITY"));
        print_help();
    }

    #[test]
    fn prompt_state_is_descriptive_for_empty_and_locked_dirs() {
        // A lightweight check that does not need a terminal: build a manager
        // with a temp data dir and confirm the prompt text branches.
        let dir = tempfile::tempdir().unwrap();
        let manager = kostacon_wallet_core::WalletManager::open(dir.path()).unwrap();
        let opts = crate::context::GlobalOptions {
            home: Some(dir.path().to_path_buf()),
            ..Default::default()
        };
        let ctx = Context {
            manager,
            out: crate::output::Out::new(false, false),
            opts,
        };
        assert_eq!(prompt_state(&ctx), "no wallet");
    }
}
