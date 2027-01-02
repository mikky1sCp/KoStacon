//! End-to-end updater tests with real executable health checks.
//!
//! These complement the unit tests in `updater.rs`: the update plan is applied
//! to fake installed programs, the real `--version` health check runs, and a
//! deliberately broken component must restore every file from its `.bak` copy.

use kostacon_dist::updater::{
    apply_plan, backup_path, plan_health_check, run_version_health_check,
};
use kostacon_dist::updater::{StagedUpdate, UpdatePlan};
use std::fs;
use std::path::{Path, PathBuf};

/// Create a fake executable that prints `name version` for `--version`.
/// `healthy = false` makes it exit with status 1 instead.
fn fake_program(dir: &Path, name: &str, version: &str, healthy: bool) -> PathBuf {
    let path = dir.join(if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_string()
    });
    let body = if cfg!(windows) {
        format!(
            "@echo off\r\necho {version}\r\n{}",
            if healthy { "exit /b 0" } else { "exit /b 1" }
        )
    } else {
        format!(
            "#!/bin/sh\necho {version}\n{}",
            if healthy { "exit 0" } else { "exit 1" }
        )
    };
    fs::write(&path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn health(path: &Path, expected: &str) -> Result<(), String> {
    run_version_health_check(path, expected)
}

#[test]
fn successful_update_replaces_both_programs_and_passes_health_checks() {
    let dir = tempfile::tempdir().unwrap();
    let install = dir.path().join("install");
    let stage = dir.path().join("stage");
    fs::create_dir_all(&install).unwrap();
    fs::create_dir_all(&stage).unwrap();

    let launcher = fake_program(&install, "kostacon", "kostacon 0.8.0", true);
    let node = fake_program(&install, "kostacond", "kostacond 0.8.0", true);
    let staged_launcher = fake_program(&stage, "kostacon.new", "kostacon 0.9.0", true);
    let staged_node = fake_program(&stage, "kostacond.new", "kostacond 0.9.0", true);

    let plan = UpdatePlan {
        version: "0.9.0".into(),
        files: vec![
            StagedUpdate {
                staged: staged_launcher,
                target: launcher.clone(),
                expected_version: Some("0.9.0".into()),
            },
            StagedUpdate {
                staged: staged_node,
                target: node.clone(),
                expected_version: Some("0.9.0".into()),
            },
        ],
    };
    let report = apply_plan(&plan, plan_health_check).expect("healthy update should apply");
    assert_eq!(report.version, "0.9.0");
    assert_eq!(report.replaced.len(), 2);
    health(&launcher, "0.9.0").unwrap();
    health(&node, "0.9.0").unwrap();
    assert!(!backup_path(&launcher).exists());
    assert!(!backup_path(&node).exists());
}

#[test]
fn integration_update_health_check_failure_rolls_back_to_previous_version() {
    let dir = tempfile::tempdir().unwrap();
    let install = dir.path().join("install");
    let stage = dir.path().join("stage");
    fs::create_dir_all(&install).unwrap();
    fs::create_dir_all(&stage).unwrap();

    let launcher = fake_program(&install, "kostacon", "kostacon 0.8.0", true);
    let node = fake_program(&install, "kostacond", "kostacond 0.8.0", true);
    // The first replacement is healthy, the second one claims success but
    // reports the old version, which must abort the whole plan.
    let staged_launcher = fake_program(&stage, "kostacon.new", "kostacon 0.9.0", true);
    let staged_node = fake_program(&stage, "kostacond.new", "kostacond 0.8.1", true);

    let plan = UpdatePlan {
        version: "0.9.0".into(),
        files: vec![
            StagedUpdate {
                staged: staged_launcher,
                target: launcher.clone(),
                expected_version: Some("0.9.0".into()),
            },
            StagedUpdate {
                staged: staged_node,
                target: node.clone(),
                expected_version: Some("0.9.0".into()),
            },
        ],
    };
    let error = apply_plan(&plan, plan_health_check).expect_err("bad version must roll back");
    assert!(
        error.to_string().contains("previous version was restored"),
        "{error}"
    );

    // Both files must be back at 0.8.0 and no backup debris may remain.
    health(&launcher, "0.8.0").unwrap();
    health(&node, "0.8.0").unwrap();
    assert!(!backup_path(&launcher).exists());
    assert!(!backup_path(&node).exists());
}

#[test]
fn failed_executable_health_check_rolls_back_even_when_staged_file_is_not_runnable() {
    let dir = tempfile::tempdir().unwrap();
    let install = dir.path().join("install");
    let stage = dir.path().join("stage");
    fs::create_dir_all(&install).unwrap();
    fs::create_dir_all(&stage).unwrap();

    let launcher = fake_program(&install, "kostacon", "kostacon 0.8.0", true);
    let broken = stage.join("kostacon.new");
    fs::write(&broken, b"not an executable").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&broken, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let plan = UpdatePlan {
        version: "0.9.0".into(),
        files: vec![StagedUpdate {
            staged: broken.clone(),
            target: launcher.clone(),
            expected_version: Some("0.9.0".into()),
        }],
    };
    // A non-executable payload on Unix and a broken .cmd on Windows must both
    // fail the real version check and restore the old launcher.
    let error = apply_plan(&plan, plan_health_check).expect_err("broken payload must roll back");
    assert!(error.to_string().contains("health check failed"), "{error}");
    health(&launcher, "0.8.0").unwrap();
    assert!(!backup_path(&launcher).exists());
}
