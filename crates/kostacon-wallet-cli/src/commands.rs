//! Implementation of every non-interactive CLI subcommand (also used by the REPL).

use crate::args::*;
use crate::context::{describe_error, Context};
use kostacon_wallet_core::backup::peek_backup;
use kostacon_wallet_core::{
    format_atomic_kst, validate_send_with_fee, AddressInfo, ContactDraft, HistoryRecord,
    PaymentUri, SettingsPatch, Theme, WalletError, WalletSummary, SEED_CONFIRM_PHRASE,
    SEND_CONFIRM_PHRASE,
};
use std::path::Path;

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create directory {}: {e}", parent.display()))?;
        }
    }
    std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("cannot set permissions on {}: {e}", path.display()))?;
    }
    Ok(())
}

fn read_text(path: &Path, what: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("cannot read {what} {}: {e}", path.display()))
}

fn text_first_line(text: &str) -> &str {
    let line = text.split('\n').next().unwrap_or("");
    line.strip_suffix('\r').unwrap_or(line)
}

#[cfg(test)]
fn address_line(address: &AddressInfo) -> String {
    format!(
        "{} (index {}, {}{})",
        address.address,
        address.index,
        if address.is_subaddress {
            "subaddress"
        } else {
            "main address"
        },
        if address.is_current { ", current" } else { "" }
    )
}

fn print_wallet_result(
    ctx: &Context,
    summary: &WalletSummary,
    address: &AddressInfo,
) -> Result<(), String> {
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "wallet": summary,
                "address": address,
                "warning": "testnet-only, unaudited UX release; never share your seed phrase or password",
            }))
            .map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "{}",
            ctx.out
                .success(&format!("Wallet '{}' is ready.", summary.name))
        );
        println!("Address: {}", address.address);
        println!(
            "Encrypted: {} (Argon2id + AES-256-GCM, format v3); addresses: {}; restore height: {}",
            if summary.encrypted { "yes" } else { "no" },
            summary.address_count,
            summary.restore_height
        );
    }
    Ok(())
}

fn cmd_create(ctx: &mut Context, args: CreateArgs) -> Result<(), String> {
    let password = ctx.new_wallet_password("New wallet password")?;
    let summary = ctx
        .manager
        .create_wallet(&args.name, password.as_str())
        .map_err(|e| describe_error(&e))?;
    let address = ctx
        .manager
        .current_address()
        .map_err(|e| describe_error(&e))?;
    print_wallet_result(ctx, &summary, &address)?;
    if !ctx.out.json {
        println!();
        println!(
            "{}",
            ctx.out
                .warning("Your 24-word seed phrase is NOT shown automatically.")
        );
        println!("Back it up now with an explicit export (password + SHOW SEED confirmation):");
        println!(
            "  kostacon-wallet-cli{} export --out seed.txt",
            ctx.opts
                .home
                .as_ref()
                .map(|h| format!(" --home {}", h.display()))
                .unwrap_or_default()
        );
        println!("Store the paper backup offline. Never share it: anyone with the phrase can spend your coins.");
        println!(
            "Next: receive funds to the address above, then run 'balance' to sync with your node."
        );
    }
    Ok(())
}

fn cmd_unlock(ctx: &mut Context, name: Option<&str>) -> Result<(), String> {
    let name = ctx.unlock_wallet(name)?;
    let summary = ctx
        .manager
        .list_wallets()
        .map_err(|e| describe_error(&e))?
        .into_iter()
        .find(|w| w.name == name)
        .ok_or_else(|| format!("wallet '{name}' disappeared"))?;
    let address = ctx
        .manager
        .current_address()
        .map_err(|e| describe_error(&e))?;
    if !ctx.out.json {
        println!(
            "{}",
            ctx.out
                .success(&format!("Wallet '{name}' unlocked for this session."))
        );
    }
    print_wallet_result(ctx, &summary, &address)
}

fn cmd_balance(ctx: &mut Context) -> Result<(), String> {
    let chain = ctx.chain_client()?;
    let summary = ctx.sync(&chain)?;
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "wallet": ctx.wallet_label(),
                "height": summary.height,
                "balance": summary.balance,
                "unit": "atomic units (1 KST = 100000000); *_kst fields are formatted",
            }))
            .map_err(|e| e.to_string())?
        );
    } else {
        let b = &summary.balance;
        println!(
            "{}",
            ctx.out.bold(&format!("Wallet: {}", ctx.wallet_label()))
        );
        println!("Chain height: {} (synced)", summary.height);
        let rows = vec![
            vec![
                "Total".into(),
                format!("{} KST", format_atomic_kst(b.total)),
                b.total.to_string(),
            ],
            vec![
                "Available".into(),
                format!("{} KST", format_atomic_kst(b.available)),
                b.available.to_string(),
            ],
            vec![
                "Immature".into(),
                format!("{} KST", format_atomic_kst(b.immature)),
                b.immature.to_string(),
            ],
            vec![
                "Spent".into(),
                format!("{} KST", format_atomic_kst(b.spent)),
                b.spent.to_string(),
            ],
        ];
        print!("{}", ctx.out.table(&["Bucket", "Amount", "Atomic"], &rows));
    }
    Ok(())
}

fn new_subaddress(ctx: &mut Context) -> Result<AddressInfo, String> {
    ctx.ensure_unlocked()?;
    ctx.manager.new_subaddress().map_err(|e| describe_error(&e))
}

fn print_address(ctx: &Context, address: &AddressInfo) -> Result<(), String> {
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(address).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "{}",
            ctx.out.bold(&format!(
                "{} receiving address",
                if address.is_current {
                    "Current"
                } else {
                    "Selected"
                }
            ))
        );
        println!("{}", address.address);
        println!(
            "Index {} · {} · {}",
            address.index,
            if address.is_subaddress {
                "subaddress"
            } else {
                "main address"
            },
            if address.is_current {
                "current"
            } else {
                "not current"
            }
        );
        if address.is_subaddress {
            println!("Share this address (or a fresh subaddress) to receive KST.");
        }
    }
    Ok(())
}

fn cmd_address(ctx: &mut Context, args: AddressArgs) -> Result<(), String> {
    let address = if args.new {
        new_subaddress(ctx)?
    } else {
        ctx.ensure_unlocked()?;
        ctx.manager
            .current_address()
            .map_err(|e| describe_error(&e))?
    };
    print_address(ctx, &address)
}

fn cmd_subaddress_list(ctx: &mut Context) -> Result<(), String> {
    ctx.ensure_unlocked()?;
    let addresses = ctx.manager.addresses().map_err(|e| describe_error(&e))?;
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&addresses).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let rows: Vec<Vec<String>> = addresses
        .iter()
        .map(|a| {
            vec![
                a.index.to_string(),
                if a.is_subaddress {
                    "subaddress".into()
                } else {
                    "main".into()
                },
                if a.is_current {
                    "yes".into()
                } else {
                    String::new()
                },
                a.address.clone(),
            ]
        })
        .collect();
    print!(
        "{}",
        ctx.out
            .table(&["Index", "Type", "Current", "Address"], &rows)
    );
    Ok(())
}

fn history_status(record: &HistoryRecord, next_height: u64) -> &'static str {
    if record.spent {
        "spent"
    } else if record.unlock_height > next_height {
        "immature"
    } else {
        "confirmed"
    }
}

fn filter_history(records: &[HistoryRecord], filter: HistoryFilter) -> Vec<HistoryRecord> {
    let mut out: Vec<HistoryRecord> = records
        .iter()
        .filter(|r| match filter {
            HistoryFilter::All => true,
            HistoryFilter::Received => r.kind == "receive",
            HistoryFilter::Coinbase => r.kind == "coinbase",
            HistoryFilter::Spent => r.spent,
        })
        .cloned()
        .collect();
    // Newest blocks first; within a transaction, the highest output index first.
    out.sort_by(|a, b| {
        b.height
            .cmp(&a.height)
            .then_with(|| b.output_index.cmp(&a.output_index))
    });
    out
}

fn history_csv(records: &[HistoryRecord]) -> String {
    let mut out = String::from(
        "txid,output_index,address_index,kind,amount_atomic,amount_kst,height,unlock_height,spent,key_image\n",
    );
    for r in records {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\n",
            r.txid,
            r.output_index,
            r.address_index,
            r.kind,
            r.amount_atomic,
            r.amount_kst,
            r.height,
            r.unlock_height,
            r.spent,
            r.key_image.as_deref().unwrap_or("")
        ));
    }
    out
}

fn cmd_history(ctx: &mut Context, args: HistoryArgs) -> Result<(), String> {
    if args.csv && ctx.out.json {
        return Err("--csv and --json cannot be combined".into());
    }
    let chain = ctx.chain_client()?;
    let summary = ctx.sync(&chain)?;
    let mut filtered = filter_history(&summary.history, args.filter);
    if let Some(limit) = args.limit {
        filtered.truncate(limit);
    }
    if args.csv {
        print!("{}", history_csv(&filtered));
        return Ok(());
    }
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&filtered).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if filtered.is_empty() {
        println!("No transactions match this filter.");
        return Ok(());
    }
    let next_height = summary.height.saturating_add(1);
    let rows: Vec<Vec<String>> = filtered
        .iter()
        .map(|r| {
            let kind = if r.spent {
                format!("{} (spent)", r.kind)
            } else {
                r.kind.clone()
            };
            vec![
                r.height.to_string(),
                kind,
                format!("{} KST", format_atomic_kst(r.amount_atomic)),
                history_status(r, next_height).to_string(),
                r.address_index.to_string(),
                crate::output::Out::short_hash(&r.txid),
            ]
        })
        .collect();
    print!(
        "{}",
        ctx.out.table(
            &["Height", "Type", "Amount", "Status", "Addr #", "TXID"],
            &rows
        )
    );
    if args.limit.is_none() && summary.history.len() != filtered.len() {
        println!("{} record(s) match the filter.", filtered.len());
    }
    Ok(())
}

fn cmd_send(
    ctx: &mut Context,
    args: SendArgs,
    chain: &dyn kostacon_wallet_core::ChainClient,
) -> Result<(), String> {
    ctx.ensure_unlocked()?;
    let (mut to, mut amount) = (args.to.clone(), args.amount.clone());
    if let Some(uri_text) = &args.uri {
        let uri = PaymentUri::parse(uri_text).map_err(|e| e.to_string())?;
        if let Some(existing) = &to {
            if existing.trim() != uri.address {
                return Err("--to conflicts with the address in --uri".into());
            }
        }
        to = Some(uri.address.clone());
        if let (Some(existing), Some(uri_amount)) = (&amount, uri.amount_atomic) {
            let existing_atomic = kostacon_wallet_core::parse_kst_to_atomic(existing)
                .map_err(|e| format!("invalid --amount: {e}"))?;
            if existing_atomic != uri_amount {
                return Err("--amount conflicts with the amount in --uri".into());
            }
        }
        if amount.is_none() {
            amount = uri.amount_atomic.map(format_atomic_kst);
        }
    }
    let to = to.ok_or_else(|| {
        "recipient is required: pass --to <address> or --uri <kostacon:...>".to_string()
    })?;
    let amount = amount.ok_or_else(|| {
        "amount is required: pass --amount <KST> or a URI with amount".to_string()
    })?;
    let summary = ctx.sync(chain)?;
    let validated =
        validate_send_with_fee(&to, &amount, args.fee.as_deref(), summary.balance.available)
            .map_err(|e| format!("invalid send form: {} ({})", e.message, e.code))?;

    if !ctx.out.json {
        println!("Review the transaction before signing:");
        let rows = vec![
            vec!["Recipient".into(), validated.address_string.clone()],
            vec![
                "Amount".into(),
                format!("{} KST", format_atomic_kst(validated.amount_atomic)),
            ],
            vec![
                "Fee".into(),
                format!("{} KST", format_atomic_kst(validated.fee_atomic)),
            ],
            vec![
                "Total".into(),
                format!("{} KST", format_atomic_kst(validated.total_atomic)),
            ],
            vec![
                "Available".into(),
                format!("{} KST", format_atomic_kst(summary.balance.available)),
            ],
        ];
        print!("{}", ctx.out.table(&["Field", "Value"], &rows));
        println!(
            "{}",
            ctx.out
                .warning("Transactions are irreversible. Verify the recipient address carefully.")
        );
    }
    ctx.confirm_phrase(
        None,
        SEND_CONFIRM_PHRASE,
        args.yes,
        "Type SEND to sign and broadcast this transaction",
    )?;
    let receipt = ctx
        .manager
        .send_transaction(
            chain,
            &validated.address,
            validated.amount_atomic,
            Some(validated.fee_atomic),
            SEND_CONFIRM_PHRASE,
        )
        .map_err(|e| describe_error(&e))?;
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&receipt).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "{}",
            ctx.out
                .success("Transaction submitted to the node's mempool.")
        );
        println!("TXID: {}", receipt.txid);
        println!(
            "Sent {} KST to {} (fee {} KST). Balance changes once a block includes it.",
            format_atomic_kst(receipt.amount_atomic),
            receipt.recipient,
            format_atomic_kst(receipt.fee_atomic)
        );
        println!(
            "Run 'balance' after mining/sync to confirm. Pending balance is not shown until mined."
        );
    }
    Ok(())
}

fn cmd_rescan(ctx: &mut Context, args: RescanArgs) -> Result<(), String> {
    let chain = ctx.chain_client()?;
    let summary = ctx.rescan(&chain, args.from)?;
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "wallet": ctx.wallet_label(),
                "from_height": args.from,
                "summary": summary,
            }))
            .map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "{}",
            ctx.out.success(&format!(
                "Rescan complete from height {}: chain height {}, {} history record(s).",
                args.from,
                summary.height,
                summary.history.len()
            ))
        );
    }
    Ok(())
}

fn cmd_export(ctx: &mut Context, args: ExportArgs) -> Result<(), String> {
    ctx.ensure_unlocked()?;
    ctx.confirm_phrase(
        args.confirm.as_deref(),
        SEED_CONFIRM_PHRASE,
        false,
        "Type SHOW SEED to reveal the seed phrase",
    )?;
    let password = ctx.wallet_password("Confirm wallet password to reveal the seed phrase")?;
    let export = ctx
        .manager
        .seed_export(password.as_str(), SEED_CONFIRM_PHRASE)
        .map_err(|e| describe_error(&e))?;
    let mnemonic = export.mnemonic().ok_or_else(|| {
        "this wallet has no BIP39 mnemonic; only the hex seed is available".to_string()
    })?;
    if let Some(path) = &args.out {
        if path.exists() {
            return Err(format!(
                "refusing to overwrite existing file {}; remove it first or choose another path",
                path.display()
            ));
        }
        write_private(path, format!("{mnemonic}\n").as_bytes())?;
        if ctx.out.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "exported": true,
                    "kind": "seed_phrase",
                    "path": path,
                    "restore_height": export.restore_height(),
                    "warning": export.warning(),
                }))
                .map_err(|e| e.to_string())?
            );
        } else {
            println!(
                "{}",
                ctx.out
                    .success(&format!("Seed phrase written to {}.", path.display()))
            );
            println!("File permissions are 0600 on Unix. Store the paper/offline copy securely and delete the file after use.");
            println!("{}", ctx.out.warning(export.warning()));
        }
    } else if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "exported": true,
                "kind": "seed_phrase",
                "mnemonic": mnemonic,
                "seed_hex": export.seed_hex(),
                "restore_height": export.restore_height(),
                "warning": export.warning(),
            }))
            .map_err(|e| e.to_string())?
        );
    } else {
        println!("{}", ctx.out.warning(export.warning()));
        println!();
        println!("{}", ctx.out.bold("Seed phrase (keep offline, on paper):"));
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
        println!("Hex seed (advanced, alternative restore format):");
        println!("{}", export.seed_hex());
        println!("Restore height: {}", export.restore_height());
        println!("{}", ctx.out.warning("The seed is now in your terminal scrollback. Clear it and never paste the seed into websites, chats or cloud notes."));
    }
    Ok(())
}

fn cmd_import(ctx: &mut Context, args: ImportArgs) -> Result<(), String> {
    if args.mnemonic_file.is_none() && args.backup_file.is_none() {
        return Err("either --mnemonic-file or --backup-file is required".into());
    }
    let new_password = ctx.new_wallet_password("New wallet password")?;
    let summary = if let Some(mnemonic_file) = &args.mnemonic_file {
        let phrase = read_text(mnemonic_file, "mnemonic file")?;
        let passphrase = match &args.passphrase_file {
            Some(path) => {
                let text = read_text(path, "passphrase file")?;
                text_first_line(&text).to_string()
            }
            None => String::new(),
        };
        ctx.manager
            .restore_from_mnemonic(
                &args.name,
                phrase.trim(),
                &passphrase,
                args.start_height,
                new_password.as_str(),
                args.address_gap,
            )
            .map_err(|e| describe_error(&e))?
    } else {
        let backup_file = args.backup_file.as_ref().ok_or("missing backup file")?;
        let backup = read_text(backup_file, "backup file")?;
        let backup_password = ctx.backup_password(false)?;
        ctx.manager
            .import_backup(
                &args.name,
                &backup,
                backup_password.as_str(),
                new_password.as_str(),
            )
            .map_err(|e| describe_error(&e))?
    };
    let address = ctx
        .manager
        .current_address()
        .map_err(|e| describe_error(&e))?;
    print_wallet_result(ctx, &summary, &address)?;
    if !ctx.out.json {
        if args.mnemonic_file.is_some() {
            println!(
                "Restored from seed phrase (scan starts at block {}). Pre-allocated {} subaddress(es) plus the main address.",
                args.start_height, args.address_gap
            );
            println!("Run 'rescan --from {}' or 'balance' to scan the chain that this birth height allows.", args.start_height);
        } else {
            println!("Restored from an encrypted backup; the backup checksum and format version were verified.");
        }
        println!("The new wallet is encrypted with the password you supplied; the backup passphrase is not stored.");
    }
    Ok(())
}

fn cmd_backup(ctx: &mut Context, args: BackupArgs) -> Result<(), String> {
    ctx.ensure_unlocked()?;
    let confirmation = if args.yes {
        true
    } else {
        ctx.confirm_phrase(
            args.confirm.as_deref(),
            "BACKUP",
            false,
            "Type BACKUP to confirm exporting an encrypted backup",
        )?;
        true
    };
    if confirmation && args.confirm.is_some() && !args.yes {
        // confirm_phrase above already validated the explicit value.
    }
    let backup_password = ctx.backup_password(true)?;
    let backup = ctx
        .manager
        .export_backup(backup_password.as_str())
        .map_err(|e| describe_error(&e))?;
    let info = peek_backup(&backup).map_err(|e| describe_error(&e))?;
    let path = match &args.out {
        Some(path) => path.clone(),
        None => ctx.manager.root().join("backups").join(format!(
            "{}-{}.kbackup",
            ctx.wallet_label(),
            kostacon_wallet_core::unix_now()
        )),
    };
    if path.exists() {
        return Err(format!(
            "refusing to overwrite existing backup file {}; choose another --out",
            path.display()
        ));
    }
    write_private(&path, backup.as_bytes())?;
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "exported": true,
                "path": path,
                "backup": info,
                "warning": "the backup is encrypted with its own passphrase; anyone holding file + passphrase can spend all funds",
            }))
            .map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "{}",
            ctx.out
                .success(&format!("Encrypted backup written to {}.", path.display()))
        );
        println!(
            "Wallet: {} · format version {} · checksum {}",
            info.wallet_name, info.format_version, info.checksum
        );
        println!("{}", ctx.out.warning("Store the file and passphrase separately, offline. The backup passphrase is NOT your wallet password and cannot be recovered."));
        println!(
            "Restore on another device: kostacon-wallet-cli import --name <name> --backup-file {}",
            path.display()
        );
    }
    Ok(())
}

fn cmd_contacts(ctx: &mut Context, command: ContactsCmd) -> Result<(), String> {
    match command {
        ContactsCmd::Add {
            name,
            address,
            note,
        } => {
            let contact = ctx
                .manager
                .contacts_add(&ContactDraft {
                    name,
                    address,
                    note,
                })
                .map_err(|e| describe_error(&e))?;
            if ctx.out.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&contact).map_err(|e| e.to_string())?
                );
            } else {
                println!(
                    "{}",
                    ctx.out.success(&format!(
                        "Contact #{} added: {} -> {}",
                        contact.id, contact.name, contact.address
                    ))
                );
            }
        }
        ContactsCmd::List => {
            let contacts = ctx.manager.contacts().map_err(|e| describe_error(&e))?;
            if ctx.out.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&contacts).map_err(|e| e.to_string())?
                );
            } else if contacts.is_empty() {
                println!("No contacts yet. Add one with: contacts add <name> <address>");
            } else {
                let rows: Vec<Vec<String>> = contacts
                    .iter()
                    .map(|c| {
                        vec![
                            c.id.to_string(),
                            c.name.clone(),
                            c.address.clone(),
                            c.note.clone(),
                        ]
                    })
                    .collect();
                print!(
                    "{}",
                    ctx.out.table(&["ID", "Name", "Address", "Note"], &rows)
                );
            }
        }
        ContactsCmd::Edit {
            id,
            name,
            address,
            note,
        } => {
            if name.is_none() && address.is_none() && note.is_none() {
                return Err(
                    "contacts edit requires at least one of --name, --address, --note".into(),
                );
            }
            let existing = ctx
                .manager
                .contacts()
                .map_err(|e| describe_error(&e))?
                .into_iter()
                .find(|c| c.id == id)
                .ok_or_else(|| format!("contact {id} not found"))?;
            let draft = ContactDraft {
                name: name.unwrap_or(existing.name),
                address: address.unwrap_or(existing.address),
                note: note.unwrap_or(existing.note),
            };
            let updated = ctx
                .manager
                .contacts_edit(id, &draft)
                .map_err(|e| describe_error(&e))?;
            if ctx.out.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&updated).map_err(|e| e.to_string())?
                );
            } else {
                println!("{}", ctx.out.success(&format!("Contact #{id} updated.")));
            }
        }
        ContactsCmd::Remove { id } => {
            let removed = ctx
                .manager
                .contacts_remove(id)
                .map_err(|e| describe_error(&e))?;
            if ctx.out.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({"removed": true, "contact": removed})
                    )
                    .map_err(|e| e.to_string())?
                );
            } else {
                println!(
                    "{}",
                    ctx.out.success(&format!(
                        "Removed contact #{} ({}).",
                        removed.id, removed.name
                    ))
                );
            }
        }
        ContactsCmd::Export { out } => {
            let json = ctx
                .manager
                .contacts_export_json()
                .map_err(|e| describe_error(&e))?;
            if let Some(path) = out {
                write_private(&path, json.as_bytes())?;
                if ctx.out.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(
                            &serde_json::json!({"exported": true, "path": path})
                        )
                        .map_err(|e| e.to_string())?
                    );
                } else {
                    println!("Contacts exported to {}.", path.display());
                }
            } else {
                println!("{json}");
            }
        }
        ContactsCmd::Import { file, replace } => {
            let json = read_text(&file, "contacts file")?;
            let report = ctx
                .manager
                .contacts_import_json(&json, replace)
                .map_err(|e| describe_error(&e))?;
            if ctx.out.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
                );
            } else {
                println!(
                    "{}",
                    ctx.out.success(&format!(
                        "Contacts imported: {}, skipped duplicates: {} ({}).",
                        report.imported,
                        report.skipped,
                        if replace {
                            "replaced the book"
                        } else {
                            "merged"
                        }
                    ))
                );
            }
        }
    }
    Ok(())
}

fn settings_table(ctx: &Context) -> String {
    let s = ctx.manager.settings();
    let rows = vec![
        vec!["Node RPC URL".into(), s.node_url.clone()],
        vec!["Theme".into(), format!("{:?}", s.theme).to_lowercase()],
        vec!["Language".into(), s.language.code().to_string()],
        vec![
            "Auto-lock (seconds)".into(),
            if s.autolock_secs == 0 {
                "0 (disabled)".into()
            } else {
                s.autolock_secs.to_string()
            },
        ],
        vec![
            "Colour output".into(),
            if s.color { "on".into() } else { "off".into() },
        ],
        vec![
            "Default wallet".into(),
            s.default_wallet.clone().unwrap_or_else(|| "(none)".into()),
        ],
    ];
    ctx.out.table(&["Setting", "Value"], &rows)
}

fn cmd_settings(ctx: &mut Context, args: SettingsArgs) -> Result<(), String> {
    let patch = SettingsPatch {
        node_url: args.node.clone(),
        theme: args.theme.map(|t| match t {
            ThemeArg::Dark => Theme::Dark,
            ThemeArg::Light => Theme::Light,
        }),
        language: args.language.map(|l| match l {
            LanguageArg::En => kostacon_wallet_core::Language::En,
            LanguageArg::Ru => kostacon_wallet_core::Language::Ru,
        }),
        autolock_secs: args.autolock,
        color: args.color.map(|c| matches!(c, OnOff::On)),
        auto_update: None,
    };
    if !patch.is_empty() {
        ctx.manager
            .update_settings(&patch)
            .map_err(|e| describe_error(&e))?;
        ctx.refresh_color();
    }
    let settings = ctx.manager.settings().clone();
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?
        );
    } else {
        print!("{}", settings_table(ctx));
        if !patch.is_empty() {
            println!("{}", ctx.out.success("Settings saved."));
        }
    }
    Ok(())
}

fn cmd_wallets(ctx: &mut Context) -> Result<(), String> {
    let wallets = ctx.manager.list_wallets().map_err(|e| describe_error(&e))?;
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&wallets).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if wallets.is_empty() {
        println!("No wallets in this data directory. Create one with 'create --name main'.");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = wallets
        .iter()
        .map(|w| {
            vec![
                w.name.clone(),
                if w.is_default {
                    "default".into()
                } else {
                    String::new()
                },
                if w.unlocked {
                    "unlocked".into()
                } else if w.is_active {
                    "active".into()
                } else {
                    "locked".into()
                },
                w.address_count.to_string(),
                w.restore_height.to_string(),
                w.created_at.to_string(),
            ]
        })
        .collect();
    print!(
        "{}",
        ctx.out.table(
            &[
                "Name",
                "Default",
                "State",
                "Addresses",
                "Restore height",
                "Created (unix)"
            ],
            &rows
        )
    );
    Ok(())
}

fn cmd_delete(ctx: &mut Context, args: DeleteArgs) -> Result<(), String> {
    ctx.confirm_phrase(
        None,
        "DELETE",
        args.yes,
        &format!("Type DELETE to permanently remove wallet '{}'", args.name),
    )?;
    let password = ctx.wallet_password(&format!("Wallet password for '{}'", args.name))?;
    ctx.manager
        .remove_wallet(&args.name, password.as_str())
        .map_err(|e| describe_error(&e))?;
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({"deleted": true, "wallet": args.name})
            )
            .map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "{}",
            ctx.out.success(&format!(
                "Wallet '{}' and its local address book were deleted.",
                args.name
            ))
        );
    }
    Ok(())
}

fn cmd_change_password(ctx: &mut Context, args: ChangePasswordArgs) -> Result<(), String> {
    ctx.ensure_unlocked()?;
    let current = ctx.wallet_password("Current wallet password")?;
    let new = ctx.new_password_for_change(args.new_password_file.as_ref())?;
    ctx.manager
        .change_password(current.as_str(), new.as_str())
        .map_err(|e| describe_error(&e))?;
    if ctx.out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({"changed": true}))
                .map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "{}",
            ctx.out.success(
                "Wallet password changed. The wallet was re-encrypted with Argon2id + AES-256-GCM."
            )
        );
    }
    Ok(())
}

/// Execute one parsed command. The caller handles process exit codes.
pub fn execute(ctx: &mut Context, command: Commands) -> Result<(), String> {
    match command {
        Commands::Repl => crate::repl::run_repl(ctx),
        Commands::Create(args) => cmd_create(ctx, args),
        Commands::Open(args) => cmd_unlock(ctx, args.name.as_deref()),
        Commands::Close => {
            let was_open = ctx.manager.close();
            if ctx.out.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({"closed": was_open}))
                        .map_err(|e| e.to_string())?
                );
            } else if was_open {
                println!("Wallet closed; the decrypted session was dropped.");
            } else {
                println!("No unlocked wallet.");
            }
            Ok(())
        }
        Commands::Lock => {
            let was_open = ctx.manager.lock();
            if ctx.out.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({"locked": was_open}))
                        .map_err(|e| e.to_string())?
                );
            } else if was_open {
                println!("{}", ctx.out.success("Wallet locked."));
            } else {
                println!("No unlocked wallet.");
            }
            Ok(())
        }
        Commands::Unlock(args) => cmd_unlock(ctx, args.name.as_deref()),
        Commands::Wallets => cmd_wallets(ctx),
        Commands::Delete(args) => cmd_delete(ctx, args),
        Commands::ChangePassword(args) => cmd_change_password(ctx, args),
        Commands::Balance => cmd_balance(ctx),
        Commands::Address(args) => cmd_address(ctx, args),
        Commands::Subaddress(cmd) => match cmd {
            SubaddressCmd::New => {
                let address = new_subaddress(ctx)?;
                print_address(ctx, &address)
            }
            SubaddressCmd::List => cmd_subaddress_list(ctx),
        },
        Commands::History(args) => cmd_history(ctx, args),
        Commands::Send(args) => {
            let chain = ctx.chain_client()?;
            cmd_send(ctx, args, &chain)
        }
        Commands::Rescan(args) => cmd_rescan(ctx, args),
        Commands::Export(args) => cmd_export(ctx, args),
        Commands::Import(args) => cmd_import(ctx, args),
        Commands::Backup(args) => cmd_backup(ctx, args),
        Commands::Contacts(cmd) => cmd_contacts(ctx, cmd),
        Commands::Settings(args) => cmd_settings(ctx, args),
    }
}

#[allow(dead_code)]
fn _assert_wallet_error_display(err: WalletError) -> String {
    describe_error(&err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(
        height: u64,
        output_index: u32,
        kind: &str,
        spent: bool,
        unlock_height: u64,
    ) -> HistoryRecord {
        HistoryRecord {
            txid: format!("{height:064x}"),
            output_index,
            address_index: 0,
            kind: kind.into(),
            amount_atomic: 100_000_000,
            amount_kst: "1.00000000".into(),
            height,
            unlock_height,
            spent,
            key_image: None,
        }
    }

    #[test]
    fn history_filter_and_sorting_are_deterministic() {
        let records = vec![
            record(5, 0, "coinbase", false, 15),
            record(6, 1, "receive", true, 16),
            record(6, 0, "receive", false, 16),
            record(8, 0, "coinbase", false, 18),
        ];
        assert_eq!(filter_history(&records, HistoryFilter::All).len(), 4);
        let all = filter_history(&records, HistoryFilter::All);
        assert_eq!(all[0].height, 8);
        assert_eq!(all[1].output_index, 1);
        assert_eq!(filter_history(&records, HistoryFilter::Received).len(), 2);
        assert_eq!(filter_history(&records, HistoryFilter::Coinbase).len(), 2);
        assert_eq!(filter_history(&records, HistoryFilter::Spent).len(), 1);
        let status_next = 17;
        assert_eq!(
            history_status(&record(5, 0, "coinbase", false, 15), status_next),
            "confirmed"
        );
        assert_eq!(
            history_status(&record(8, 0, "coinbase", false, 18), status_next),
            "immature"
        );
        assert_eq!(
            history_status(&record(6, 1, "receive", true, 16), status_next),
            "spent"
        );
    }

    #[test]
    fn csv_export_has_stable_header_and_escapes_nothing_unexpected() {
        let mut r = record(9, 2, "receive", true, 19);
        r.key_image = Some("ab".repeat(32));
        let csv = history_csv(&[r]);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            "txid,output_index,address_index,kind,amount_atomic,amount_kst,height,unlock_height,spent,key_image"
        );
        assert!(lines[1].ends_with(&format!(",true,{}", "ab".repeat(32))));
    }

    #[test]
    fn address_line_describes_main_and_subaddresses() {
        let main = AddressInfo {
            index: 0,
            address: "kst1main".into(),
            major: 0,
            minor: 0,
            is_subaddress: false,
            is_current: false,
        };
        let sub = AddressInfo {
            index: 3,
            address: "ksub1sub".into(),
            major: 0,
            minor: 3,
            is_subaddress: true,
            is_current: true,
        };
        assert!(address_line(&main).contains("main address"));
        let line = address_line(&sub);
        assert!(line.contains("index 3"));
        assert!(line.contains("subaddress"));
        assert!(line.contains("current"));
    }
}
