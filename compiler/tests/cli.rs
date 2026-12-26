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
