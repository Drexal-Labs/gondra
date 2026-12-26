use std::{fs, process::Command};
use tempfile::tempdir;

#[test]
fn completion_and_help_do_not_need_a_project() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("gondra.toml"), "[").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_gondra"))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap()
    };
    for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
        let out = run(&["completion", shell]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("gondra"));
    }
    for args in [
        &["--help"][..],
        &["generate", "--help"],
        &["migrate", "--help"],
        &["update", "--help"],
    ] {
        assert!(run(args).status.success());
    }
    let bad = run(&["--json", "update", "--check"]);
    assert_eq!(bad.status.code(), Some(2));
    let data: serde_json::Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert_eq!(data["ok"], false);
    let bad = run(&["--json", "postgresql://someuser:sample-credential@host/db"]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&bad.stdout).contains("sample-credential"));
}

#[test]
fn development_and_doctor_report_schema_and_toolchain_failures() {
    let dir = tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_gondra"))
            .current_dir(dir.path())
            .env_remove("GONDRA_CONFIG")
            .env_remove("GONDRA_ENV")
            .args(args)
            .output()
            .unwrap()
    };
    let init = run(&["--non-interactive", "init", "--module", "example.com/shop"]);
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let dev = run(&["dev", "--once", "--quiet"]);
    assert!(dev.status.success());
    assert!(dev.stdout.is_empty());
    assert!(run(&["--json", "doctor"]).status.success());
    fs::write(dir.path().join("schema/schema.gondra"), "broken").unwrap();
    assert!(!run(&["dev", "--once"]).status.success());
    let doctor = run(&["--json", "doctor"]);
    assert!(!doctor.status.success());
    assert!(String::from_utf8_lossy(&doctor.stdout).contains("FAIL Schema"));
}
