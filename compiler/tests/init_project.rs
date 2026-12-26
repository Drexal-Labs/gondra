use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn run(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_gondra"))
        .current_dir(cwd)
        .env_remove("GONDRA_CONFIG")
        .env_remove("GONDRA_ENV")
        .args(args)
        .output()
        .unwrap()
}
fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn named_init_scaffolds_a_standalone_project_without_modifying_parent_module() {
    let t = tempdir().unwrap();
    let dir = t.path();
    fs::write(
        dir.join("go.mod"),
        "module example.com/parent\n\ngo 1.25.0\n",
    )
    .unwrap();
    fs::create_dir(dir.join("ignored")).unwrap();
    success(run(
        dir,
        &[
            "--non-interactive",
            "init",
            "ignored/../my app",
            "--module",
            "example.com/myapp",
        ],
    ));
    let root = dir.join("my app");
    for file in [
        "go.mod",
        "schema/schema.gondra",
        "db/client.go",
        "db/schema.sql",
        "seed/main.go",
        "cmd/example/main.go",
        "gondra.toml",
    ] {
        assert!(root.join(file).is_file(), "missing {file}");
    }
    assert!(root.join("migrations").is_dir());
    assert!(fs::read_to_string(root.join("migrations/.gitattributes"))
        .unwrap()
        .contains("migration.sql -text"));
    assert!(fs::read_to_string(root.join("go.mod"))
        .unwrap()
        .contains(&format!(
            "github.com/Drexal-Labs/gondra v{}",
            env!("CARGO_PKG_VERSION")
        )));
    assert!(fs::read_to_string(root.join("cmd/example/main.go"))
        .unwrap()
        .contains("example.com/myapp/db"));
    let config = fs::read_to_string(root.join("gondra.toml")).unwrap();
    assert!(!config.contains(dir.to_str().unwrap()));
    assert_eq!(
        fs::read_to_string(dir.join("go.mod")).unwrap(),
        "module example.com/parent\n\ngo 1.25.0\n"
    );
    success(run(&root, &["validate"]));
    success(run(&root, &["generate"]));
}

#[test]
fn init_preserves_existing_go_project_and_validates_before_writing() {
    let t = tempdir().unwrap();
    let dir = t.path();
    let gomod = "module example.com/old\n\ngo 1.25.0\n";
    fs::write(dir.join("go.mod"), gomod).unwrap();
    fs::write(dir.join("go.sum"), "").unwrap();
    fs::write(
        dir.join("schema.gondra"),
        "model Broken { id Impossible @id }",
    )
    .unwrap();
    assert!(!run(dir, &["init"]).status.success());
    assert!(!dir.join("gondra.toml").exists());
    assert!(!dir.join("db").exists());
    let source = "model Note { id UUID @id @default(uuid()) content String }";
    fs::write(dir.join("schema.gondra"), source).unwrap();
    fs::create_dir(dir.join("seed")).unwrap();
    fs::write(dir.join("seed/main.go"), "// owned by application\n").unwrap();
    success(run(dir, &["init"]));
    assert_eq!(
        fs::read_to_string(dir.join("schema.gondra")).unwrap(),
        source
    );
    assert_eq!(fs::read_to_string(dir.join("go.mod")).unwrap(), gomod);
    assert_eq!(
        fs::read_to_string(dir.join("seed/main.go")).unwrap(),
        "// owned by application\n"
    );
    assert!(!run(dir, &["init"]).status.success());
    success(run(dir, &["validate"]));
}

#[test]
fn configuration_rejects_unknown_environment_and_invalid_provider_before_offline_validation() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("schema.gondra"),
        "model Item { id Int @id }",
    )
    .unwrap();
    fs::write(
        dir.path().join("gondra.toml"),
        "[database]\nprovider='sqlite'\n",
    )
    .unwrap();
    assert!(!run(dir.path(), &["validate"]).status.success());
    fs::write(dir.path().join("gondra.toml"),"[database]\nprovider='postgresql'\nurl='${GONDRA_UNSET_SECRET_FOR_TEST}'\n[project]\nname='demo'\nversion='1.0.0'\ndescription='Sample'\n[compiler]\ngofmt='gofmt'\n[studio]\nport=0\nwrite=false\n[environments.test.database]\nprovider='postgresql'\n").unwrap();
    success(run(dir.path(), &["--env", "test", "validate"]));
    assert!(!run(dir.path(), &["--env", "prod-typo", "validate"])
        .status
        .success());
}

#[test]
fn schema_diagnostics_preserve_positions_without_disclosing_credentials() {
    let source="datasource db {\n provider = \"postgresql\"\n url = \"postgresql://account:sentinel@localhost/private\"\n}\nmodel User { id Int @id }";
    let err = gondra::schema::parse(source).unwrap_err();
    assert!(err.contains("schema:3"));
    assert!(!err.contains("sentinel"));
    assert!(!err.contains("account"));
    let diagnostic=gondra::schema::redact_credentials("dial postgres://name:sentinel@host/db?sslmode=require then password='other sentinel' and sslpassword=another");
    assert!(!diagnostic.contains("sentinel"));
    assert!(!diagnostic.contains("another"));
    let dir = tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_gondra"));
    child
        .current_dir(dir.path())
        .args(["--json", "validate", "schema.gondra"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    fs::write(dir.path().join("schema.gondra"), source).unwrap();
    let result = child.output().unwrap();
    assert!(!result.status.success());
    assert!(!String::from_utf8_lossy(&result.stdout).contains("sentinel"));
}

#[test]
fn seed_output_hides_the_decoded_password_and_keeps_the_error() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    fs::write(
        dir.join("go.mod"),
        "module example.com/seedtest\n\ngo 1.25.0\n",
    )
    .unwrap();
    fs::create_dir(dir.join("seed")).unwrap();
    fs::write(dir.join("seed/main.go"),"package main\nimport (\"fmt\";\"os\")\nfunc main(){fmt.Println(os.Getenv(\"DATABASE_URL\"));fmt.Fprintln(os.Stderr,\"database login failed: sentinel!value\");os.Exit(1)}\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_gondra"))
        .current_dir(dir)
        .env(
            "DATABASE_URL",
            "postgres://me:sentinel%21value@localhost/demo",
        )
        .env_remove("GONDRA_CONFIG")
        .env_remove("GONDRA_ENV")
        .args(["--json", "db", "seed"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let rendered = format!(
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!rendered.contains("sentinel"), "{rendered}");
    assert!(rendered.contains("database login failed"), "{rendered}");
}

#[test]
fn missing_go_removes_new_project_and_reports_an_actionable_error() {
    let dir = tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gondra"))
        .current_dir(dir.path())
        .env_remove("GONDRA_CONFIG")
        .env_remove("GONDRA_ENV")
        .env("PATH", dir.path())
        .args(["--non-interactive", "init", "newapp"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Go 1.25"));
    assert!(!dir.path().join("newapp").exists());
}
