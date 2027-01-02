//! `kostacon-release` - release-key and signature helper for KoStacon.
//!
//! Usage:
//!   kostacon-release keygen --secret-out release.key --public-out release-key.pub [--force]
//!   kostacon-release sign --key release.key [--signature FILE.minisig]
//!                         [--comment "trusted comment"] [--untrusted "..."] FILE
//!   kostacon-release verify --key release-key.pub [--signature FILE.minisig] FILE

#![forbid(unsafe_code)]

use kostacon_dist::minisign::{generate_keypair, parse_secret_seed, sign_bytes};
use kostacon_dist::{verify_bytes, DistError, PublicKey, SOFTWARE_VERSION};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "\
kostacon-release - KoStacon release signing helper (minisign-compatible)

USAGE:
    kostacon-release keygen --secret-out <FILE> --public-out <FILE> [--force]
    kostacon-release sign --key <SECRET_HEX_FILE> [--signature <OUT.minisig>]
                          [--comment <TRUSTED_COMMENT>] [--untrusted <COMMENT>] <FILE>
    kostacon-release verify --key <PUBLIC_KEY_FILE> [--signature <FILE.minisig>] <FILE>
    kostacon-release --version

The secret key file is a 64-character hex Ed25519 seed. Store it only in a
secret manager / CI secret and never commit it. Signatures use the modern
minisign 'ED' (Blake2b-512 prehash) format and are verifiable with minisign.
";

fn arg_value(args: &[String], flag: &str) -> Result<Option<String>, String> {
    if let Some(index) = args.iter().position(|arg| arg == flag) {
        return args
            .get(index + 1)
            .cloned()
            .map(Some)
            .ok_or_else(|| format!("{flag} requires a value"));
    }
    if let Some(arg) = args.iter().find(|arg| arg.starts_with(&format!("{flag}="))) {
        return Ok(Some(arg[flag.len() + 1..].to_string()));
    }
    Ok(None)
}

fn positional(args: &[String], flags_with_values: &[&str], switches: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
            continue;
        }
        if switches.contains(&arg.as_str()) {
            continue;
        }
        if flags_with_values.contains(&arg.as_str()) {
            skip = true;
            continue;
        }
        if flags_with_values
            .iter()
            .any(|flag| arg.starts_with(&format!("{flag}=")))
        {
            continue;
        }
        out.push(arg.clone());
    }
    out
}

fn default_signature_path(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_os_string();
    name.push(".minisig");
    PathBuf::from(name)
}

fn cmd_keygen(args: &[String]) -> Result<(), String> {
    let secret_out = arg_value(args, "--secret-out")?
        .ok_or_else(|| "--secret-out <FILE> is required".to_string())?;
    let public_out = arg_value(args, "--public-out")?
        .ok_or_else(|| "--public-out <FILE> is required".to_string())?;
    let force = args.iter().any(|arg| arg == "--force");
    let secret_path = PathBuf::from(&secret_out);
    let public_path = PathBuf::from(&public_out);
    if !force && (secret_path.exists() || public_path.exists()) {
        return Err("refusing to overwrite an existing key file (pass --force to rotate)".into());
    }
    let (secret_hex, public) = generate_keypair();
    // Sanity check before writing: the generated seed must round-trip.
    parse_secret_seed(&secret_hex).map_err(|error| error.to_string())?;
    for path in [&secret_path, &public_path] {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
        }
    }
    fs::write(&secret_path, format!("{secret_hex}\n")).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&secret_path, fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    fs::write(&public_path, public.to_public_file()).map_err(|error| error.to_string())?;
    println!(
        "secret key: {} (keep private, mode 0600)",
        secret_path.display()
    );
    println!("public key: {}", public_path.display());
    println!("public key id: {}", key_id_hex(&public.key_id));
    Ok(())
}

fn key_id_hex(key_id: &[u8; 8]) -> String {
    key_id.iter().map(|byte| format!("{byte:02X}")).collect()
}

fn cmd_sign(args: &[String]) -> Result<(), String> {
    let key_path =
        arg_value(args, "--key")?.ok_or_else(|| "--key <FILE> is required".to_string())?;
    let files = positional(
        args,
        &["--key", "--signature", "--comment", "--untrusted"],
        &[],
    );
    if files.len() != 1 {
        return Err("sign expects exactly one FILE".into());
    }
    let file = PathBuf::from(&files[0]);
    let signature_path = arg_value(args, "--signature")?
        .map(PathBuf::from)
        .unwrap_or_else(|| default_signature_path(&file));
    let text = arg_value(args, "--comment")?.unwrap_or_else(|| {
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        format!("timestamp:{unix}\tfile:{name}\tv{SOFTWARE_VERSION}")
    });
    let untrusted = arg_value(args, "--untrusted")?
        .unwrap_or_else(|| format!("signature from KoStacon release key v{SOFTWARE_VERSION}"));
    let secret_hex = fs::read_to_string(&key_path).map_err(|error| error.to_string())?;
    let data = fs::read(&file).map_err(|error| error.to_string())?;
    let signature =
        sign_bytes(&secret_hex, &data, &text, &untrusted).map_err(|error| error.to_string())?;
    fs::write(&signature_path, signature).map_err(|error| error.to_string())?;
    println!("signed {} -> {}", file.display(), signature_path.display());
    Ok(())
}

fn cmd_verify(args: &[String]) -> Result<(), String> {
    let key_path =
        arg_value(args, "--key")?.ok_or_else(|| "--key <FILE> is required".to_string())?;
    let files = positional(args, &["--key", "--signature"], &[]);
    if files.len() != 1 {
        return Err("verify expects exactly one FILE".into());
    }
    let file = PathBuf::from(&files[0]);
    let signature_path = arg_value(args, "--signature")?
        .map(PathBuf::from)
        .unwrap_or_else(|| default_signature_path(&file));
    let key_text = fs::read_to_string(&key_path).map_err(|error| error.to_string())?;
    let public = PublicKey::parse(&key_text).map_err(|error| error.to_string())?;
    let data = fs::read(&file).map_err(|error| error.to_string())?;
    let signature = fs::read_to_string(&signature_path).map_err(|error| error.to_string())?;
    verify_bytes(&public, &data, &signature).map_err(|error: DistError| error.to_string())?;
    println!(
        "signature OK: {} ({})",
        file.display(),
        signature_path.display()
    );
    Ok(())
}

fn run(args: &[String]) -> Result<(), String> {
    let Some(command) = args.first().map(String::as_str) else {
        print!("{HELP}");
        return Ok(());
    };
    match command {
        "-h" | "--help" | "help" => {
            print!("{HELP}");
            Ok(())
        }
        "-V" | "--version" | "version" => {
            println!(
                "kostacon-release {SOFTWARE_VERSION} (minisign-compatible Ed25519/Blake2b-512)"
            );
            Ok(())
        }
        "keygen" => cmd_keygen(&args[1..]),
        "sign" => cmd_sign(&args[1..]),
        "verify" => cmd_verify(&args[1..]),
        other => Err(format!("unknown command '{other}' (try --help)")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}
