//! Command-line grammar for `kostacon-wallet-cli` (clap 4).

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "kostacon-wallet-cli",
    version,
    about = "KoStacon Wallet CLI — testnet-only local wallet with REPL and scriptable commands",
    after_help = "SECURITY: never pass passwords as command-line arguments. Use a prompt, KOSTACON_WALLET_PASSWORD, KOSTACON_BACKUP_PASSWORD, --password-file or --password-stdin. The protocol, schema v3 and cryptography are unchanged from v0.4.0."
)]
pub struct Cli {
    /// Data directory (default: $KOSTACON_HOME or ~/.kostacon)
    #[arg(long, global = true)]
    pub home: Option<PathBuf>,
    /// Node RPC URL for this run (default: settings.json value)
    #[arg(long, global = true)]
    pub node: Option<String>,
    /// Bearer token for the node RPC (prefer KOSTACON_RPC_TOKEN)
    #[arg(long, global = true)]
    pub rpc_token: Option<String>,
    /// PEM CA certificate for an https:// node URL
    #[arg(long, global = true)]
    pub rpc_ca: Option<PathBuf>,
    /// Disable ANSI colour for this run
    #[arg(long, global = true)]
    pub no_color: bool,
    /// Emit machine-readable JSON where the command supports it
    #[arg(long, global = true)]
    pub json: bool,
    /// Read the wallet password from the first line of this file (mode 0600 recommended)
    #[arg(long, global = true)]
    pub password_file: Option<PathBuf>,
    /// Read the wallet password from the first line of stdin
    #[arg(long, global = true)]
    pub password_stdin: bool,
    /// Read a backup passphrase from the first line of this file (or KOSTACON_BACKUP_PASSWORD)
    #[arg(long, global = true)]
    pub backup_password_file: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Enter the interactive REPL (also used when no command is given)
    Repl,
    /// Create a new random wallet with a fresh 24-word BIP39 seed phrase
    Create(CreateArgs),
    /// Create a subaddress or list addresses
    #[command(subcommand)]
    Subaddress(SubaddressCmd),
    /// Open (unlock) a wallet and make it the default for this data directory
    Open(OpenArgs),
    /// Close and drop the unlocked session
    Close,
    /// Lock the unlocked wallet immediately
    Lock,
    /// Unlock the current/default wallet
    Unlock(UnlockArgs),
    /// List wallets in the data directory
    Wallets,
    /// Delete a wallet directory after password verification
    Delete(DeleteArgs),
    /// Change the wallet encryption password
    ChangePassword(ChangePasswordArgs),
    /// Show the synced balance
    Balance,
    /// Show the current receiving address, or allocate a new subaddress
    Address(AddressArgs),
    /// Show wallet transaction history
    History(HistoryArgs),
    /// Send KST: validate, confirm with SEND, locally sign and broadcast
    Send(SendArgs),
    /// Rescan the chain for owned outputs
    Rescan(RescanArgs),
    /// Export the seed phrase after password re-entry and SHOW SEED confirmation
    Export(ExportArgs),
    /// Restore a wallet from a seed phrase file or an encrypted backup file
    Import(ImportArgs),
    /// Export an encrypted, checksummed backup that can be restored on any device
    Backup(BackupArgs),
    /// Manage the local address book
    #[command(subcommand)]
    Contacts(ContactsCmd),
    /// Show or update local settings (node, theme, language, auto-lock, colour)
    Settings(SettingsArgs),
}

#[derive(Debug, Args)]
pub struct CreateArgs {
    /// Wallet name (1-32 ASCII letters, digits, '-' or '_')
    #[arg(long)]
    pub name: String,
}

#[derive(Debug, Subcommand)]
pub enum SubaddressCmd {
    /// Allocate the next deterministic subaddress
    New,
    /// List all allocated addresses
    List,
}

#[derive(Debug, Args)]
pub struct OpenArgs {
    /// Wallet name; defaults to the current/default wallet
    #[arg(long)]
    pub name: Option<String>,
}

#[derive(Debug, Args)]
pub struct UnlockArgs {
    /// Wallet name; defaults to the current/default wallet
    #[arg(long)]
    pub name: Option<String>,
}

#[derive(Debug, Args)]
pub struct DeleteArgs {
    #[arg(long)]
    pub name: String,
    /// Skip the interactive DELETE confirmation (password is still required)
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct ChangePasswordArgs {
    /// Read the new password from this file
    #[arg(long)]
    pub new_password_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct AddressArgs {
    /// Allocate a new subaddress instead of showing the current one
    #[arg(long)]
    pub new: bool,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum HistoryFilter {
    All,
    Received,
    Coinbase,
    Spent,
}

#[derive(Debug, Args)]
pub struct HistoryArgs {
    #[arg(long, value_enum, default_value_t = HistoryFilter::All)]
    pub filter: HistoryFilter,
    /// Show at most N records (newest first by height, then output index)
    #[arg(long)]
    pub limit: Option<usize>,
    /// Emit CSV to stdout (same columns as the wallet-core/RPC history export)
    #[arg(long)]
    pub csv: bool,
}

#[derive(Debug, Args)]
pub struct SendArgs {
    /// Recipient kst1.../ksub1... address (or use --uri)
    #[arg(long)]
    pub to: Option<String>,
    /// Amount in KST, e.g. 1.25 (up to 8 decimal places)
    #[arg(long)]
    pub amount: Option<String>,
    /// Fee in KST (default: 0.01 base fee)
    #[arg(long)]
    pub fee: Option<String>,
    /// Optional kostacon: payment URI; fills --to/--amount when absent
    #[arg(long)]
    pub uri: Option<String>,
    /// Non-interactive confirmation equivalent to typing SEND
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct RescanArgs {
    /// First block height to scan (0 = full scan from genesis)
    #[arg(long, default_value_t = 0)]
    pub from: u64,
}

#[derive(Debug, Args)]
pub struct ExportArgs {
    /// Write the seed phrase to this file (mode 0600) instead of stdout
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Explicit confirmation phrase, must be "SHOW SEED" (interactive prompt if omitted)
    #[arg(long)]
    pub confirm: Option<String>,
}

#[derive(Debug, Args)]
pub struct ImportArgs {
    /// Name of the new wallet
    #[arg(long)]
    pub name: String,
    /// BIP39 mnemonic file (12-24 words); read as UTF-8 text, trimmed
    #[arg(long, conflicts_with = "backup_file")]
    pub mnemonic_file: Option<PathBuf>,
    /// .kbackup file created by 'backup'
    #[arg(long, conflicts_with = "mnemonic_file")]
    pub backup_file: Option<PathBuf>,
    /// First block height to scan when restoring from a mnemonic (0 = full scan)
    #[arg(long, default_value_t = 0)]
    pub start_height: u64,
    /// Number of subaddresses to pre-allocate on mnemonic restore (plus the main address)
    #[arg(long, default_value_t = 20)]
    pub address_gap: u32,
    /// Read the optional BIP39 passphrase from the first line of this file
    #[arg(long)]
    pub passphrase_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct BackupArgs {
    /// Output .kbackup path (default: <data-dir>/backups/<name>-<unix-time>.kbackup)
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Back up passphrase confirmation phrase "BACKUP" (interactive prompt if omitted)
    #[arg(long)]
    pub confirm: Option<String>,
    /// Non-interactive confirmation equivalent to typing BACKUP
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Subcommand)]
pub enum ContactsCmd {
    /// Add a contact (address checksum is validated)
    Add {
        name: String,
        address: String,
        #[arg(long, default_value = "")]
        note: String,
    },
    /// List contacts
    List,
    /// Edit one or more fields of a contact
    Edit {
        id: u64,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        address: Option<String>,
        #[arg(long)]
        note: Option<String>,
    },
    /// Remove a contact by id
    Remove { id: u64 },
    /// Export the address book as JSON (stdout unless --out is given)
    Export {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Import a contacts JSON file (merge by default, --replace swaps the whole book)
    Import {
        file: PathBuf,
        #[arg(long)]
        replace: bool,
    },
}

#[derive(Debug, Args)]
pub struct SettingsArgs {
    /// RPC URL, e.g. http://127.0.0.1:18081
    #[arg(long)]
    pub node: Option<String>,
    #[arg(long, value_enum)]
    pub theme: Option<ThemeArg>,
    #[arg(long, value_enum)]
    pub language: Option<LanguageArg>,
    /// Auto-lock idle seconds (0 disables)
    #[arg(long)]
    pub autolock: Option<u64>,
    #[arg(long, value_enum)]
    pub color: Option<OnOff>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ThemeArg {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum LanguageArg {
    En,
    Ru,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum OnOff {
    On,
    Off,
}
