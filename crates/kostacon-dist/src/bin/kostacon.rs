//! `kostacon` - the single command a normal person needs.
//!
//! `kostacon` opens the wallet GUI. `kostacon doctor`, `kostacon node`,
//! `kostacon update`, `kostacon verify` and `kostacon --version` cover the
//! remaining user-facing tasks without requiring knowledge of binary names.

#![forbid(unsafe_code)]

use kostacon_dist::manifest::{verify_and_parse_manifest, Component, UpdateDecision};
use kostacon_dist::minisign::sha256_hex;
use kostacon_dist::updater::{
    apply_plan, curl_download, curl_get_text, plan_health_check, run_version_health_check,
    select_installed_artifacts, verify_artifact_file,
};
use kostacon_dist::{
    host_target, verify_bytes, Channel, PublicKey, ReleaseInfo, StagedUpdate, UpdatePlan,
    RELEASE_CHANNEL, RELEASE_PUBLIC_KEY, SOFTWARE_VERSION,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/mikky1sCp/KoStacon/releases/latest/download/update-manifest.json";
const MAX_TEXT_BYTES: u64 = 1024 * 1024;

const HELP: &str = "\
kostacon - KoStacon testnet node + wallet (v0.8.0, unaudited testnet only)

USAGE:
    kostacon                         Open the wallet GUI (first run starts onboarding)
    kostacon gui [OPTIONS]           Same as above; options are passed to kostacon-wallet-gui
    kostacon doctor [OPTIONS]        Check installation, node connection, chain and version
    kostacon node [OPTIONS]          Run the full node (kostacond)
    kostacon cli [OPTIONS]           Scriptable wallet CLI
    kostacon tui [OPTIONS]           Terminal wallet UI
    kostacon update check            Check the signed update manifest
    kostacon update apply [--yes]    Download, verify, install; roll back if health check fails
    kostacon update auto             Check and apply an update non-interactively (for timers)
    kostacon verify [FILE]           Verify a release file with the pinned KoStacon key
    kostacon version                 Version, protocol, schema, channel and audit status
    kostacon help

GLOBAL OPTIONS:
    --version                        Print version/protocol/audit information
    --no-auto-update                 Disable update checks for this invocation
                                     (or set KOSTACON_NO_AUTO_UPDATE=1)
    -h, --help                       Print this help

UPDATE OPTIONS:
    --manifest-url <URL>             Signed manifest URL (default: latest GitHub release;
                                     env KOSTACON_UPDATE_MANIFEST_URL)
    --manifest <FILE>                Local manifest path (for offline verification/tests)
    --signature <FILE>               Detached .minisig (default: manifest + .minisig)
    --channel <stable|beta>          Channel to accept (default: stable)
    --install-dir <DIR>              Directory containing installed binaries
    --components <LIST>              all,node,wallet,cli (comma-separated; default: installed)
    --yes                            Required for non-interactive 'update apply'
    --json                           Machine-readable output

VERIFY OPTIONS:
    --signature <FILE>               Detached .minisig (default: FILE.minisig)
    --key <FILE>                     Override the pinned release public key (not recommended)

The updater verifies the manifest signature with the key compiled into this
binary, verifies every artifact's SHA-256, checks each staged binary with
`--version`, then atomically replaces installed files. If any health check
fails, all files are rolled back. KoStacon is TESTNET ONLY; coins have no value.
";

const EXE_SUFFIX: &str = if cfg!(windows) { ".exe" } else { "" };

fn print_version(no_auto_update: bool) {
    let info = ReleaseInfo::current();
    println!("{}", info.render_version());
    if no_auto_update {
        println!("update checks: disabled for this invocation (--no-auto-update)");
    }
}

fn sibling_binary(name: &str) -> Result<PathBuf, String> {
    let exe =
        std::env::current_exe().map_err(|error| format!("cannot locate kostacon: {error}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "kostacon has no parent directory".to_string())?;
    let candidate = dir.join(format!("{name}{EXE_SUFFIX}"));
    if candidate.is_file() {
        return Ok(candidate);
    }
    Err(format!(
        "{} was not found next to kostacon ({}). Reinstall KoStacon or add the install directory to PATH.",
        candidate.file_name().unwrap_or_default().to_string_lossy(),
        dir.display()
    ))
}

fn dispatch(name: &str, args: &[String]) -> ExitCode {
    let binary = match sibling_binary(name) {
        Ok(binary) => binary,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(127);
        }
    };
    match Command::new(&binary).args(args).status() {
        Ok(status) => ExitCode::from(status.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(error) => {
            eprintln!("error: could not start {}: {error}", binary.display());
            ExitCode::from(126)
        }
    }
}

fn flag_value(args: &[String], flag: &str) -> Result<Option<String>, String> {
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

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|arg| arg == flag)
}

fn read_manifest_source(args: &[String]) -> Result<(Vec<u8>, Option<String>), String> {
    if let Some(path) = flag_value(args, "--manifest")? {
        let bytes = fs::read(&path).map_err(|error| format!("cannot read {path}: {error}"))?;
        return Ok((bytes, Some(path)));
    }
    let url = flag_value(args, "--manifest-url")?
        .or_else(|| std::env::var("KOSTACON_UPDATE_MANIFEST_URL").ok())
        .unwrap_or_else(|| DEFAULT_MANIFEST_URL.to_string());
    let bytes = curl_get_text(&url, MAX_TEXT_BYTES).map_err(|error| error.to_string())?;
    Ok((bytes.into_bytes(), Some(url)))
}

fn read_signature(args: &[String], manifest_source: Option<&str>) -> Result<String, String> {
    if let Some(path) = flag_value(args, "--signature")? {
        return fs::read_to_string(&path).map_err(|error| format!("cannot read {path}: {error}"));
    }
    let source = manifest_source.ok_or_else(|| "manifest source is unknown".to_string())?;
    if source.starts_with("http://") || source.starts_with("https://") {
        let url = format!("{source}.minisig");
        return curl_get_text(&url, MAX_TEXT_BYTES).map_err(|error| error.to_string());
    }
    let sig_path = format!("{source}.minisig");
    fs::read_to_string(&sig_path).map_err(|error| format!("cannot read {sig_path}: {error}"))
}

fn load_trusted_manifest(
    args: &[String],
) -> Result<(kostacon_dist::UpdateManifest, String), String> {
    let (bytes, source) = read_manifest_source(args)?;
    let signature = read_signature(args, source.as_deref())?;
    let public = PublicKey::parse(RELEASE_PUBLIC_KEY)
        .map_err(|error| format!("embedded release key is invalid: {error}"))?;
    let manifest = verify_and_parse_manifest(&bytes, &signature, &public)
        .map_err(|error| format!("refusing manifest: {error}"))?;
    Ok((manifest, source.unwrap_or_else(|| "<manifest>".into())))
}

fn parse_channel(args: &[String]) -> Result<Channel, String> {
    match flag_value(args, "--channel")? {
        Some(value) => value.parse(),
        None => Ok(RELEASE_CHANNEL),
    }
}

fn parse_components(args: &[String]) -> Result<Vec<Component>, String> {
    let Some(value) = flag_value(args, "--components")? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for part in value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        out.push(match part {
            "all" => Component::All,
            "node" => Component::Node,
            "wallet" => Component::Wallet,
            "cli" => Component::Cli,
            other => {
                return Err(format!(
                    "unknown component '{other}' (expected all, node, wallet or cli)"
                ))
            }
        });
    }
    Ok(out)
}

fn current_install_dir(args: &[String]) -> Result<PathBuf, String> {
    if let Some(dir) = flag_value(args, "--install-dir")? {
        return Ok(PathBuf::from(dir));
    }
    let exe =
        std::env::current_exe().map_err(|error| format!("cannot locate kostacon: {error}"))?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "cannot determine install directory".to_string())
}

fn cmd_update_verify_manifest(args: &[String]) -> Result<ExitCode, String> {
    let (manifest, source) = load_trusted_manifest(args)?;
    if has_flag(args, "--json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest).map_err(|error| error.to_string())?
        );
    } else {
        println!("signature OK: {source}");
        println!(
            "manifest: kostacon {} ({}) protocol {} min compatible {} ({} artifacts)",
            manifest.version,
            manifest.channel,
            manifest.protocol_version,
            manifest.min_compatible_version,
            manifest.artifacts.len()
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_update_check(args: &[String]) -> Result<ExitCode, String> {
    let (manifest, _source) = load_trusted_manifest(args)?;
    let channel = parse_channel(args)?;
    let decision = manifest
        .decision(SOFTWARE_VERSION, channel)
        .map_err(|error| error.to_string())?;
    if has_flag(args, "--json") {
        let payload = match &decision {
            UpdateDecision::Available { current, latest } => serde_json::json!({
                "status": "available", "current": current, "latest": latest,
                "channel": channel, "version": manifest.version, "notes_url": manifest.notes_url
            }),
            UpdateDecision::UpToDate { current, latest } => serde_json::json!({
                "status": "up_to_date", "current": current, "latest": latest, "channel": channel
            }),
            UpdateDecision::TooOld { current, minimum } => serde_json::json!({
                "status": "too_old", "current": current, "minimum": minimum,
                "version": manifest.version
            }),
            UpdateDecision::ChannelMismatch { installed, offered } => serde_json::json!({
                "status": "channel_mismatch", "installed": installed, "offered": offered
            }),
            UpdateDecision::ProtocolMismatch { installed, offered } => serde_json::json!({
                "status": "protocol_mismatch", "installed": installed, "offered": offered
            }),
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).map_err(|error| error.to_string())?
        );
        return Ok(ExitCode::SUCCESS);
    }
    match decision {
        UpdateDecision::Available { current, latest } => {
            println!("Update available: {current} -> {latest} (signed manifest verified).");
            if let Some(url) = &manifest.notes_url {
                println!("Release notes: {url}");
            }
            println!("Install with: kostacon update apply --yes");
        }
        UpdateDecision::UpToDate { current, latest } => {
            println!("KoStacon {current} is up to date (latest on {channel}: {latest}).");
        }
        UpdateDecision::TooOld { current, minimum } => {
            println!(
                "Installed version {current} is older than the minimum compatible version {minimum}."
            );
            println!("Automatic update is disabled; download and reinstall the current release.");
            return Ok(ExitCode::from(3));
        }
        UpdateDecision::ChannelMismatch { installed, offered } => {
            println!("Installed channel is {installed}, but the manifest is for {offered}.");
            return Ok(ExitCode::from(4));
        }
        UpdateDecision::ProtocolMismatch { installed, offered } => {
            println!(
                "This update changes the protocol from {installed} to {offered}. Automatic in-place update is refused; follow the migration notes in the release instead."
            );
            return Ok(ExitCode::from(5));
        }
    }
    Ok(ExitCode::SUCCESS)
}

struct Staging {
    dir: PathBuf,
    files: Vec<StagedUpdate>,
}

fn stage_downloads(
    manifest: &kostacon_dist::UpdateManifest,
    install_dir: &Path,
    components: &[Component],
) -> Result<Staging, String> {
    let artifacts = select_installed_artifacts(manifest, install_dir, components);
    if artifacts.is_empty() {
        return Err(format!(
            "none of the manifest artifacts match installed binaries in {} (target {})",
            install_dir.display(),
            host_target()
        ));
    }
    let dir = install_dir.join(format!(".kostacon-update-{}", manifest.version));
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .map_err(|error| format!("cannot clear {}: {error}", dir.display()))?;
    }
    fs::create_dir_all(&dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;

    let mut files = Vec::new();
    let result = (|| -> Result<(), String> {
        for (index, artifact) in artifacts.iter().enumerate() {
            let download = dir.join(format!("{index:02}-{}.download", artifact.binary));
            println!("Downloading {} ...", artifact.binary);
            if let Err(error) = curl_download(&artifact.url, &download) {
                return Err(format!("download failed for {}: {error}", artifact.binary));
            }
            verify_artifact_file(artifact, &download)
                .map_err(|error| format!("{} rejected: {error}", artifact.binary))?;
            let staged = dir.join(format!("{}.new", artifact.binary));
            fs::rename(&download, &staged).map_err(|error| error.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&staged, fs::Permissions::from_mode(0o755));
            }
            // Health-check the staged binary before any installed file moves.
            run_version_health_check(&staged, &manifest.version).map_err(|error| {
                format!("staged {} failed health check: {error}", artifact.binary)
            })?;
            println!("  verified sha256 + --version ({})", manifest.version);
            files.push(StagedUpdate {
                staged,
                target: install_dir.join(&artifact.binary),
                expected_version: Some(manifest.version.clone()),
            });
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&dir);
        return Err(error);
    }
    Ok(Staging { dir, files })
}

fn cmd_internal_apply(args: &[String]) -> ExitCode {
    let Some(plan_path) = args.first() else {
        eprintln!("error: --internal-apply requires a plan file");
        return ExitCode::from(2);
    };
    let plan_text = match fs::read_to_string(plan_path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("error: cannot read update plan: {error}");
            return ExitCode::from(2);
        }
    };
    let plan: UpdatePlan = match serde_json::from_str(&plan_text) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("error: invalid update plan: {error}");
            return ExitCode::from(2);
        }
    };
    let staging_dir = Path::new(plan_path)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    // On Windows the parent must finish exiting before its .exe can be
    // replaced. All artifacts were already verified before this helper ran.
    std::thread::sleep(std::time::Duration::from_millis(1200));
    let result = apply_plan(&plan, plan_health_check);
    let report_path = staging_dir.join("result.json");
    match &result {
        Ok(report) => {
            let _ = fs::write(
                &report_path,
                serde_json::to_string_pretty(report).unwrap_or_default(),
            );
            let _ = fs::remove_dir_all(&staging_dir);
            ExitCode::SUCCESS
        }
        Err(error) => {
            let _ = fs::write(
                &report_path,
                serde_json::json!({"ok": false, "error": error.to_string()}).to_string(),
            );
            ExitCode::from(1)
        }
    }
}

fn cmd_update_apply(args: &[String]) -> Result<ExitCode, String> {
    if !has_flag(args, "--yes") {
        return Err("'update apply' replaces installed binaries; pass --yes to confirm".into());
    }
    let (manifest, _source) = load_trusted_manifest(args)?;
    let channel = parse_channel(args)?;
    let decision = manifest
        .decision(SOFTWARE_VERSION, channel)
        .map_err(|error| error.to_string())?;
    match decision {
        UpdateDecision::UpToDate { current, .. } => {
            println!("KoStacon {current} is already up to date.");
            return Ok(ExitCode::SUCCESS);
        }
        UpdateDecision::TooOld { current, minimum } => {
            return Err(format!(
                "installed version {current} is older than minimum compatible {minimum}; reinstall manually"
            ));
        }
        UpdateDecision::ChannelMismatch { installed, offered } => {
            return Err(format!(
                "manifest channel {offered} does not match installed channel {installed}"
            ));
        }
        UpdateDecision::ProtocolMismatch { installed, offered } => {
            return Err(format!(
                "manifest protocol {offered} does not match installed protocol {installed}; refusing an in-place update"
            ));
        }
        UpdateDecision::Available { current, latest } => {
            println!("Updating KoStacon {current} -> {latest} (signed manifest verified).");
        }
    }
    let install_dir = current_install_dir(args)?;
    let components = parse_components(args)?;
    let staging = stage_downloads(&manifest, &install_dir, &components)?;
    let plan = UpdatePlan {
        version: manifest.version.clone(),
        files: staging.files.clone(),
    };
    let current_exe = std::env::current_exe().ok();
    let replaces_running = cfg!(windows)
        && current_exe.as_ref().is_some_and(|exe| {
            plan.files.iter().any(|file| {
                file.target
                    .file_name()
                    .zip(exe.file_name())
                    .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
            })
        });
    if replaces_running {
        let plan_path = staging.dir.join("plan.json");
        fs::write(
            &plan_path,
            serde_json::to_string_pretty(&plan).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let helper = plan
            .files
            .iter()
            .find(|file| {
                file.target
                    .file_name()
                    .zip(current_exe.as_ref().and_then(|exe| exe.file_name()))
                    .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
            })
            .map(|file| file.staged.clone())
            .ok_or_else(|| "could not find staged launcher for Windows handoff".to_string())?;
        Command::new(&helper)
            .arg("--internal-apply")
            .arg(&plan_path)
            .spawn()
            .map_err(|error| format!("could not start update helper: {error}"))?;
        println!(
            "Update helper started. It will finish replacing the files and verify each binary."
        );
        println!("If anything fails, the previous versions are restored automatically.");
        return Ok(ExitCode::SUCCESS);
    }

    match apply_plan(&plan, plan_health_check) {
        Ok(report) => {
            let _ = fs::remove_dir_all(&staging.dir);
            println!(
                "Updated {} file(s) to KoStacon {}. Previous versions were removed after all health checks passed.",
                report.replaced.len(),
                report.version
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(error) => {
            // Keep the staging directory on failure so the error is diagnosable.
            Err(format!(
                "{error} (staging files kept in {})",
                staging.dir.display()
            ))
        }
    }
}

/// Read the GUI/persisted `auto_update` opt-out from `<wallet home>/settings.json`.
/// Missing files or fields keep the default (enabled).
fn wallet_auto_update_enabled(args: &[String]) -> bool {
    let home = match flag_value(args, "--home") {
        Ok(Some(path)) => PathBuf::from(path),
        _ => match std::env::var_os("KOSTACON_HOME") {
            Some(path) => PathBuf::from(path),
            None => {
                let base = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
                match base {
                    Some(base) => PathBuf::from(base).join(".kostacon"),
                    None => return true,
                }
            }
        },
    };
    let settings = home.join("settings.json");
    let Ok(text) = fs::read_to_string(settings) else {
        return true;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return true;
    };
    value
        .get("auto_update")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

fn cmd_update(args: &[String], no_auto_update: bool) -> ExitCode {
    let Some(sub) = args.first().map(String::as_str) else {
        eprintln!(
            "error: update needs a subcommand: check, apply, auto, verify-manifest (try 'kostacon help')"
        );
        return ExitCode::from(2);
    };
    if matches!(sub, "check" | "apply" | "auto") {
        if no_auto_update {
            println!(
                "Automatic update checks and installation are disabled for this invocation (--no-auto-update)."
            );
            return ExitCode::SUCCESS;
        }
        if std::env::var("KOSTACON_NO_AUTO_UPDATE").as_deref() == Ok("1") {
            eprintln!("Update checks are disabled by KOSTACON_NO_AUTO_UPDATE=1.");
            return ExitCode::SUCCESS;
        }
    }
    let rest = &args[1..];
    let result = match sub {
        "check" => cmd_update_check(rest),
        "apply" => cmd_update_apply(rest),
        "auto" => {
            if !wallet_auto_update_enabled(rest) {
                println!("Automatic updates are disabled in the GUI settings (auto_update=false).");
                println!("Re-enable the setting or run 'kostacon update apply --yes' manually.");
                return ExitCode::SUCCESS;
            }
            let mut with_yes = rest.to_vec();
            if !has_flag(&with_yes, "--yes") && !has_flag(&with_yes, "--json") {
                with_yes.push("--yes".into());
            }
            cmd_update_apply(&with_yes)
        }
        "verify-manifest" => cmd_update_verify_manifest(rest),
        other => Err(format!("unknown update subcommand '{other}'")),
    };
    match result {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(1)
        }
    }
}

fn cmd_verify(args: &[String]) -> ExitCode {
    let key_path = match flag_value(args, "--key") {
        Ok(value) => value,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(2);
        }
    };
    let signature_path = match flag_value(args, "--signature") {
        Ok(value) => value,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(2);
        }
    };
    let mut files = Vec::new();
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
            continue;
        }
        if arg == "--key" || arg == "--signature" {
            skip = true;
            continue;
        }
        if arg.starts_with("--key=") || arg.starts_with("--signature=") {
            continue;
        }
        files.push(arg.clone());
    }
    if files.len() != 1 {
        eprintln!("error: verify expects exactly one FILE");
        return ExitCode::from(2);
    }
    let file = PathBuf::from(&files[0]);
    let sig_path = signature_path
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("{}.minisig", file.display())));
    let key_text = match key_path {
        Some(path) => match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("error: cannot read key {path}: {error}");
                return ExitCode::from(2);
            }
        },
        None => RELEASE_PUBLIC_KEY.to_string(),
    };
    let public = match PublicKey::parse(&key_text) {
        Ok(key) => key,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(2);
        }
    };
    let data = match fs::read(&file) {
        Ok(data) => data,
        Err(error) => {
            eprintln!("error: cannot read {}: {error}", file.display());
            return ExitCode::from(2);
        }
    };
    let signature = match fs::read_to_string(&sig_path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("error: cannot read {}: {error}", sig_path.display());
            return ExitCode::from(2);
        }
    };
    match verify_bytes(&public, &data, &signature) {
        Ok(()) => {
            println!(
                "signature OK: {} (sha256 {})",
                file.display(),
                sha256_hex(&data)
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!(
                "error: signature check FAILED for {}: {error}",
                file.display()
            );
            ExitCode::from(1)
        }
    }
}

fn run(args: &[String]) -> ExitCode {
    let no_auto_update = has_flag(args, "--no-auto-update")
        || std::env::var("KOSTACON_NO_AUTO_UPDATE").as_deref() == Ok("1");
    let filtered: Vec<String> = args
        .iter()
        .filter(|arg| arg.as_str() != "--no-auto-update")
        .cloned()
        .collect();
    let Some(first) = filtered.first().map(String::as_str) else {
        return dispatch("kostacon-wallet-gui", &[]);
    };
    match first {
        "-h" | "--help" | "help" => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        "-V" | "--version" => {
            print_version(no_auto_update);
            ExitCode::SUCCESS
        }
        "version" => {
            print_version(no_auto_update);
            ExitCode::SUCCESS
        }
        "gui" | "wallet" => dispatch("kostacon-wallet-gui", &filtered[1..]),
        "doctor" => dispatch("kostacon-doctor", &filtered[1..]),
        "node" => dispatch("kostacond", &filtered[1..]),
        "cli" => dispatch("kostacon-wallet-cli", &filtered[1..]),
        "tui" => dispatch("kostacon-wallet-tui", &filtered[1..]),
        "devnet" => dispatch("kostacon-devnet", &filtered[1..]),
        "update" => cmd_update(&filtered[1..], no_auto_update),
        "verify" => cmd_verify(&filtered[1..]),
        "--internal-apply" => cmd_internal_apply(&filtered[1..]),
        other => {
            eprintln!("error: unknown command '{other}'");
            eprintln!("Run 'kostacon help' to see available commands.");
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run(&args)
}
