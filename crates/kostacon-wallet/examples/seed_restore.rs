//! Restore a KoStacon wallet from a BIP39 mnemonic and print its first addresses.
//!
//! Usage (offline):
//! ```text
//! cargo run --offline -p kostacon-wallet --example seed_restore -- \
//!     "<12/15/18/21/24 words>" [passphrase] [wallet-out.json]
//! ```
//!
//! * Index 0 is the main `kst1...` address; indexes 1.. are `ksub1...`
//!   subaddresses `(major = 0, minor = index)`.
//! * If an output path is given, the restored wallet is written as a v2 wallet
//!   file: AES-256-GCM encrypted when `KOSTACON_NEW_WALLET_PASSWORD` is set and
//!   non-empty, otherwise plaintext (with the usual unencrypted-seed warning).
//!
//! The same phrase and passphrase always reproduce the same addresses, so this
//! is the recovery path for a lost `wallet.json`.

use kostacon_wallet::Wallet;

fn main() {
    let mut args = std::env::args().skip(1);
    let phrase = match args.next() {
        Some(p) => p,
        None => {
            eprintln!("usage: seed_restore \"<bip39 words>\" [passphrase] [wallet-out.json]");
            std::process::exit(2);
        }
    };
    let passphrase = args.next().unwrap_or_default();
    let out = args.next();

    let mut wallet = match Wallet::from_mnemonic(&phrase, &passphrase) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("invalid mnemonic: {e}");
            std::process::exit(1);
        }
    };
    let words = wallet.mnemonic().split_whitespace().count();
    println!("BIP39 restore ok ({words} words)");

    let (index, main) = wallet.allocate_address();
    println!("main    index {index}  {}", main.encode());
    for _ in 0..2 {
        let (index, sub) = wallet.allocate_address();
        println!("sub     index {index}  {}", sub.encode());
    }

    if let Some(path) = out {
        let result = match std::env::var("KOSTACON_NEW_WALLET_PASSWORD") {
            Ok(pw) if !pw.is_empty() => wallet.save_encrypted(&path, &pw),
            _ => wallet.save(&path),
        };
        match result {
            Ok(()) => println!("saved wallet to {path}"),
            Err(e) => {
                eprintln!("failed to save wallet: {e}");
                std::process::exit(1);
            }
        }
    }
}
