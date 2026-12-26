use std::{
    fs,
    process::{Command, Output},
};
use tempfile::tempdir;

fn cli(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_gondra"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn success(result: Output) {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn init_validate_and_regenerate() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    success(cli(path, &["init"]));
    assert!(!cli(path, &["init"]).status.success());
    success(cli(path, &["validate"]));
    success(cli(path, &["generate"]));
    let before = fs::read(path.join("db/client.go")).unwrap();
    let ddl = fs::read_to_string(path.join("db/schema.sql")).unwrap();
    assert!(ddl.contains("gen_random_uuid()"));
    success(cli(path, &["generate"]));
    assert_eq!(fs::read(path.join("db/client.go")).unwrap(), before);
    assert_eq!(fs::read_to_string(path.join("db/schema.sql")).unwrap(), ddl);
    fs::write(path.join("db/schema.sql"), "handwritten").unwrap();
    assert!(!cli(path, &["generate"]).status.success());
    assert_eq!(
        fs::read_to_string(path.join("db/schema.sql")).unwrap(),
        "handwritten"
    );
}

#[test]
fn profiles_json_format_and_go_module_init() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    fs::write(dir.join("go.mod"), "module example.com/shop\n\ngo 1.25.0\n").unwrap();
    success(cli(dir, &["init"]));
    let seed = fs::read_to_string(dir.join("seed/main.go")).unwrap();
    assert!(seed.contains("example.com/shop/db"));
    assert!(dir.join("gondra.toml").is_file());
    let project = r#"
[paths]
schema = "schema.gondra"
client = "generated"
[environments.test.paths]
client = "test-client"
[database]
url = "${UNSET_OFFLINE_DATABASE}"
"#;
    fs::write(dir.join("gondra.toml"), project).unwrap();
    let src="// Leading\nmodel Item{id Int @id // Key\n path String @default(\"left // right\") @@index([path])} // Table\n";
    fs::write(dir.join("schema.gondra"), src).unwrap();
    assert!(!cli(dir, &["format", "--check"]).status.success());
    success(cli(dir, &["format"]));
    let formatted = fs::read_to_string(dir.join("schema.gondra")).unwrap();
    for text in [
        "// Leading",
        "// Key",
        "// Table",
        "left // right",
        "  @@index([path])",
    ] {
        assert!(formatted.contains(text), "{formatted}")
    }
    success(cli(dir, &["format", "--check"]));
    let result = cli(dir, &["--json", "--env", "test", "generate"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(parsed["ok"], true);
    assert!(dir.join("test-client/client.go").is_file());
    let missing = cli(dir, &["--json", "validate", "absent.gondra"]);
    assert!(!missing.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&missing.stdout).unwrap()["ok"],
        false
    );
    let version = cli(dir, &["--json", "version"]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&version.stdout).unwrap()["data"]["version"],
        env!("CARGO_PKG_VERSION")
    );
}
