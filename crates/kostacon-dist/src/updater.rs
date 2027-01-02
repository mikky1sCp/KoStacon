//! Safe, signed, atomic updates with automatic rollback.
//!
//! The updater never trusts an unsigned manifest and never extracts archives:
//! the signed manifest lists individual binaries with their SHA-256. Each
//! downloaded file is verified before the current binary is touched. During
//! installation the old file is kept as `<name>.bak`; if any binary fails its
//! `--version` health check, every file from the plan is rolled back.

use crate::error::DistError;
use crate::manifest::{Component, UpdateArtifact, UpdateManifest};
use crate::minisign::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// One verified binary waiting to replace an installed binary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedUpdate {
    /// Verified file in a temporary staging directory.
    pub staged: PathBuf,
    /// Destination inside the install directory.
    pub target: PathBuf,
    /// Version the new binary must report from `--version`.
    pub expected_version: Option<String>,
}

/// Serializable plan used by the detached Windows helper as well as in tests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePlan {
    pub version: String,
    pub files: Vec<StagedUpdate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyReport {
    pub version: String,
    pub replaced: Vec<PathBuf>,
}

/// `<name>.bak`, e.g. `kostacond.exe.bak` (keeps the real extension visible).
pub fn backup_path(target: &Path) -> PathBuf {
    let mut name: OsString = target.as_os_str().to_os_string();
    name.push(".bak");
    PathBuf::from(name)
}

/// Verify a file's SHA-256 before it is allowed into the staging plan.
pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<(), DistError> {
    let bytes = fs::read(path)?;
    let actual = sha256_hex(&bytes);
    if actual != expected_hex.to_ascii_lowercase() {
        return Err(DistError::ChecksumMismatch {
            expected: expected_hex.to_ascii_lowercase(),
            actual,
        });
    }
    Ok(())
}

/// Run `<binary> --version` and require the expected version in its stdout.
pub fn run_version_health_check(binary: &Path, expected_version: &str) -> Result<(), String> {
    let output = Command::new(binary)
        .arg("--version")
        .output()
        .map_err(|error| format!("could not execute {}: {error}", binary.display()))?;
    if !output.status.success() {
        return Err(format!(
            "{} --version exited with {}",
            binary.display(),
            output.status
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.contains(expected_version) {
        return Err(format!(
            "{} --version did not report {expected_version}: {}",
            binary.display(),
            stdout.trim().replace('\n', " | ")
        ));
    }
    Ok(())
}

/// Health-check adapter matching [`apply_plan`]'s callback signature.
/// Entries without an expected version are accepted without running a command.
pub fn plan_health_check(path: &Path, expected: Option<&str>) -> Result<(), String> {
    match expected {
        Some(version) => run_version_health_check(path, version),
        None => Ok(()),
    }
}

/// Atomically apply a plan with rollback on any failure.
///
/// `verify` is called after every file has been swapped into place. Production
/// callers pass [`run_version_health_check`]; tests inject deterministic
/// failures to exercise rollback.
pub fn apply_plan<F>(plan: &UpdatePlan, mut verify: F) -> Result<ApplyReport, DistError>
where
    F: FnMut(&Path, Option<&str>) -> Result<(), String>,
{
    if plan.files.is_empty() {
        return Err(DistError::InvalidManifest(
            "update plan contains no files".into(),
        ));
    }
    let mut seen = BTreeSet::new();
    for file in &plan.files {
        if !file.staged.is_file() {
            return Err(DistError::Io(format!(
                "staged file is missing: {}",
                file.staged.display()
            )));
        }
        if file.staged == file.target {
            return Err(DistError::Io(format!(
                "staged and target paths are identical: {}",
                file.target.display()
            )));
        }
        if !seen.insert(file.target.clone()) {
            return Err(DistError::Io(format!(
                "duplicate target in update plan: {}",
                file.target.display()
            )));
        }
        let parent = file.target.parent().ok_or_else(|| {
            DistError::Io(format!("target has no parent: {}", file.target.display()))
        })?;
        if !parent.is_dir() {
            return Err(DistError::Io(format!(
                "install directory does not exist: {}",
                parent.display()
            )));
        }
    }

    // Backup every existing target first. If any backup fails, restore those
    // already moved and do not touch any destination file.
    let mut backed_up: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut installed: Vec<&StagedUpdate> = Vec::new();
    let outcome = (|| -> Result<(), DistError> {
        for file in &plan.files {
            let backup = backup_path(&file.target);
            if file.target.exists() {
                if backup.exists() {
                    fs::remove_file(&backup)?;
                }
                if let Err(error) = fs::rename(&file.target, &backup) {
                    return Err(DistError::Io(format!(
                        "could not back up {}: {error}",
                        file.target.display()
                    )));
                }
                backed_up.push((file.target.clone(), backup));
            }
            if let Err(error) = fs::rename(&file.staged, &file.target) {
                return Err(DistError::Io(format!(
                    "could not install {}: {error}",
                    file.target.display()
                )));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&file.target, fs::Permissions::from_mode(0o755));
            }
            installed.push(file);
        }

        for file in &installed {
            if let Err(detail) = verify(&file.target, file.expected_version.as_deref()) {
                let binary = file
                    .target
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| file.target.display().to_string());
                return Err(DistError::HealthCheckFailed {
                    binary,
                    detail,
                    rolled_back: false,
                });
            }
        }
        Ok(())
    })();

    if let Err(error) = outcome {
        let mut rollback_failure: Option<DistError> = None;
        // Remove newly installed files first, then restore backups. Files that
        // did not exist before are simply removed.
        for file in installed.iter().rev() {
            if file.target.exists() {
                if let Err(io) = fs::remove_file(&file.target) {
                    rollback_failure.get_or_insert(DistError::RollbackFailed {
                        binary: file.target.display().to_string(),
                        detail: io.to_string(),
                    });
                }
            }
        }
        for (target, backup) in backed_up.iter().rev() {
            if backup.exists() {
                if target.exists() {
                    let _ = fs::remove_file(target);
                }
                if let Err(io) = fs::rename(backup, target) {
                    rollback_failure.get_or_insert(DistError::RollbackFailed {
                        binary: target.display().to_string(),
                        detail: io.to_string(),
                    });
                }
            }
        }
        return Err(match (error, rollback_failure) {
            (DistError::HealthCheckFailed { binary, detail, .. }, None) => {
                DistError::HealthCheckFailed {
                    binary,
                    detail,
                    rolled_back: true,
                }
            }
            (_, Some(rollback)) => rollback,
            (other, None) => other,
        });
    }

    // Success: remove backups only after every health check passed.
    for (_, backup) in &backed_up {
        let _ = fs::remove_file(backup);
    }
    Ok(ApplyReport {
        version: plan.version.clone(),
        replaced: plan.files.iter().map(|file| file.target.clone()).collect(),
    })
}

/// Build a staging plan entry after verifying the downloaded artifact.
pub fn verify_artifact_file(artifact: &UpdateArtifact, path: &Path) -> Result<(), DistError> {
    verify_file_sha256(path, &artifact.sha256)?;
    if let Some(expected_size) = artifact.size {
        let actual = fs::metadata(path)?.len();
        if actual != expected_size {
            return Err(DistError::InvalidManifest(format!(
                "artifact {} has size {actual}, manifest says {expected_size}",
                artifact.binary
            )));
        }
    }
    Ok(())
}

/// Pick artifacts from a trusted manifest for the current host that correspond
/// to binaries actually installed in `install_dir`. Installed components are
/// updated; absent optional components are left alone.
pub fn select_installed_artifacts<'a>(
    manifest: &'a UpdateManifest,
    install_dir: &Path,
    components: &[Component],
) -> Vec<&'a UpdateArtifact> {
    manifest
        .artifacts_for_host()
        .into_iter()
        .filter(|artifact| {
            components.is_empty()
                || artifact.component == Component::All
                || components.contains(&artifact.component)
        })
        .filter(|artifact| install_dir.join(&artifact.binary).is_file())
        .collect()
}

/// Download a URL to a file with the system `curl` binary. HTTPS certificates
/// are verified by curl (never pass `-k`). Used only for signed manifests and
/// checksum-verified artifacts; a download failure is never fatal to existing
/// binaries.
pub fn curl_download(url: &str, dest: &Path) -> Result<(), DistError> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let status = Command::new("curl")
        .args([
            "-fsSL",
            "--retry",
            "2",
            "--connect-timeout",
            "20",
            "--max-time",
            "600",
            "--proto",
            "=https,http,file",
            "--proto-redir",
            "=https,http",
            "-o",
        ])
        .arg(dest)
        .arg(url)
        .status()
        .map_err(|error| {
            DistError::Command(format!(
                "could not start curl (install curl or download the release manually): {error}"
            ))
        })?;
    if !status.success() {
        return Err(DistError::Command(format!(
            "curl failed for {url} with status {status}"
        )));
    }
    Ok(())
}

/// Download a small text resource (manifest/signature) with a size ceiling.
pub fn curl_get_text(url: &str, max_bytes: u64) -> Result<String, DistError> {
    let temp = std::env::temp_dir().join(format!(
        "kostacon-fetch-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    curl_download(url, &temp)?;
    let metadata = fs::metadata(&temp)?;
    if metadata.len() > max_bytes {
        let _ = fs::remove_file(&temp);
        return Err(DistError::Command(format!(
            "{url} is larger than the {max_bytes}-byte limit"
        )));
    }
    let bytes = fs::read(&temp)?;
    let _ = fs::remove_file(&temp);
    String::from_utf8(bytes).map_err(|_| DistError::Command(format!("{url} is not UTF-8 text")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staged(dir: &Path, name: &str, content: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn successful_update_replaces_files_and_removes_backups() {
        let dir = tempfile::tempdir().unwrap();
        let stage = dir.path().join("stage");
        fs::create_dir_all(&stage).unwrap();
        let target = dir.path().join("kostacon");
        fs::write(&target, "old").unwrap();
        let new = staged(&stage, "kostacon.new", "new");
        let plan = UpdatePlan {
            version: "0.8.0".into(),
            files: vec![StagedUpdate {
                staged: new,
                target: target.clone(),
                expected_version: Some("0.8.0".into()),
            }],
        };
        let mut seen = Vec::new();
        let report = apply_plan(&plan, |path, version| {
            seen.push((path.to_path_buf(), version.map(str::to_string)));
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert!(!backup_path(&target).exists());
        assert!(!stage.join("kostacon.new").exists());
        assert_eq!(report.replaced, vec![target]);
        assert_eq!(seen[0].1.as_deref(), Some("0.8.0"));
    }

    #[test]
    fn failed_health_check_rolls_back_every_file_including_new_ones() {
        let dir = tempfile::tempdir().unwrap();
        let stage = dir.path().join("stage");
        fs::create_dir_all(&stage).unwrap();
        let first = dir.path().join("kostacond");
        let second = dir.path().join("kostacon");
        let added = dir.path().join("new-tool");
        fs::write(&first, "old-node").unwrap();
        fs::write(&second, "old-launcher").unwrap();
        let plan = UpdatePlan {
            version: "0.9.0".into(),
            files: vec![
                StagedUpdate {
                    staged: staged(&stage, "node.new", "new-node"),
                    target: first.clone(),
                    expected_version: Some("0.9.0".into()),
                },
                StagedUpdate {
                    staged: staged(&stage, "launcher.new", "new-launcher"),
                    target: second.clone(),
                    expected_version: Some("0.9.0".into()),
                },
                StagedUpdate {
                    staged: staged(&stage, "added.new", "new-tool"),
                    target: added.clone(),
                    expected_version: None,
                },
            ],
        };
        let error = apply_plan(&plan, |path, expected| {
            if path == second && expected == Some("0.9.0") {
                Err("simulated crash on startup".into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert!(matches!(
            error,
            DistError::HealthCheckFailed {
                rolled_back: true,
                ..
            }
        ));
        assert_eq!(fs::read_to_string(&first).unwrap(), "old-node");
        assert_eq!(fs::read_to_string(&second).unwrap(), "old-launcher");
        assert!(!added.exists());
        assert!(!backup_path(&first).exists());
        assert!(!backup_path(&second).exists());
    }

    #[test]
    fn checksum_and_size_mismatch_are_rejected_before_any_swap() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("artifact");
        fs::write(&file, b"artifact bytes").unwrap();
        let artifact = UpdateArtifact {
            component: Component::All,
            target: "x86_64-pc-windows-msvc".into(),
            binary: "kostacon.exe".into(),
            url: "https://example.invalid/kostacon.exe".into(),
            sha256: sha256_hex(b"artifact bytes"),
            size: Some(14),
        };
        verify_artifact_file(&artifact, &file).unwrap();
        let mut wrong_hash = artifact.clone();
        wrong_hash.sha256 = sha256_hex(b"other");
        assert!(matches!(
            verify_artifact_file(&wrong_hash, &file),
            Err(DistError::ChecksumMismatch { .. })
        ));
        let mut wrong_size = artifact;
        wrong_size.size = Some(999);
        assert!(verify_artifact_file(&wrong_size, &file).is_err());
    }

    #[test]
    fn missing_staged_file_or_duplicate_target_is_rejected_without_changes() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("tool");
        fs::write(&target, "old").unwrap();
        let plan = UpdatePlan {
            version: "0.8.0".into(),
            files: vec![StagedUpdate {
                staged: dir.path().join("missing"),
                target: target.clone(),
                expected_version: None,
            }],
        };
        assert!(apply_plan(&plan, |_, _| Ok(())).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");

        let new = staged(dir.path(), "new", "new");
        let duplicate = UpdatePlan {
            version: "0.8.0".into(),
            files: vec![
                StagedUpdate {
                    staged: new.clone(),
                    target: target.clone(),
                    expected_version: None,
                },
                StagedUpdate {
                    staged: new,
                    target: target.clone(),
                    expected_version: None,
                },
            ],
        };
        assert!(apply_plan(&duplicate, |_, _| Ok(())).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
    }

    #[test]
    fn version_health_check_reads_real_command_output() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir
            .path()
            .join(if cfg!(windows) { "fake.cmd" } else { "fake.sh" });
        if cfg!(windows) {
            fs::write(&script, "@echo off\r\necho fake 0.8.0\r\n").unwrap();
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::write(&script, "#!/bin/sh\necho fake 0.8.0\n").unwrap();
                fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        run_version_health_check(&script, "0.8.0").unwrap();
        assert!(run_version_health_check(&script, "0.9.0").is_err());
        assert!(run_version_health_check(&dir.path().join("missing"), "0.8.0").is_err());
    }
}
