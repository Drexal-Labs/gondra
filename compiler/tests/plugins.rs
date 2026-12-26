use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::{tempdir, TempDir};

fn run(project: &Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_gondra"))
        .args(args)
        .current_dir(project)
        .output()
        .unwrap();
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.success(), ok, "{args:?}: {output}");
    output
}
fn schema(path: &Path) {
    fs::write(
        path.join("schema.gondra"),
        "enum Role { ADMIN USER }\nmodel User { id UUID @id name String? roles Role[] }",
    )
    .unwrap();
}
struct Fixture {
    dir: TempDir,
    project: PathBuf,
    registry: PathBuf,
    key: SigningKey,
    index: Value,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        let project = dir.path().join("project with spaces");
        let registry = dir.path().join("local registry");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(registry.join("packages")).unwrap();
        schema(&project);
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).unwrap();
        let key = SigningKey::from_bytes(&seed);
        fs::write(project.join("gondra.toml"),format!("[plugins]\nregistry = '../local registry'\ncache = 'package cache'\npublic_key = '{}'\n",hex::encode(key.verifying_key().to_bytes()))).unwrap();
        Self {
            dir,
            project,
            registry,
            key,
            index: json!({"format":1,"packages":{}}),
        }
    }
    fn release(
        &mut self,
        name: &str,
        version: &str,
        deps: Value,
        compat: &str,
        kind: &str,
    ) -> String {
        let meta = json!({"dependencies":deps,"kind":kind,"gondra":compat});
        let blob=serde_json::to_vec(&json!({"name":name,"version":version,"metadata":meta,"title":name,
            "descriptions":{format!("User.{}",if name=="@test/style"{"name"}else{"id"}):format!("{name} {version}")}})).unwrap();
        let sha = hex::encode(Sha256::digest(&blob));
        fs::write(self.registry.join(format!("packages/{sha}.json")), &blob).unwrap();
        self.index["packages"][name][version] = json!({"metadata":meta,"sha256":sha,"signature":hex::encode(self.key.sign(&blob).to_bytes())});
        sha
    }
    fn publish(&self) {
        let bytes = serde_json::to_vec_pretty(&self.index).unwrap();
        fs::write(self.registry.join("index.json"), &bytes).unwrap();
        fs::write(
            self.registry.join("index.sig"),
            hex::encode(self.key.sign(&bytes).to_bytes()),
        )
        .unwrap();
    }
    fn cli(&self, args: &[&str], ok: bool) -> String {
        run(&self.project, args, ok)
    }
    fn generate(&self, ok: bool) -> String {
        self.cli(
            &["generate", "--schema", "schema.gondra", "--out", "db"],
            ok,
        )
    }
}
#[test]
fn bundled_plugin_is_offline_and_never_overwrites_handwritten_outputs() {
    let p = tempdir().unwrap();
    let dir = p.path();
    schema(dir);
    assert!(run(dir, &["plugin", "list"], true).contains("No plugins installed"));
    run(
        dir,
        &["plugin", "add", "@gondra/generator-openapi", "--offline"],
        true,
    );
    let output = dir.join("db/gondra-plugin.gondra.generator-openapi.openapi.json");
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    fs::write(&output, "handwritten").unwrap();
    run(dir, &["generate", "--out", "db"], false);
    assert_eq!(fs::read_to_string(&output).unwrap(), "handwritten");
    fs::remove_file(&output).unwrap();
    run(dir, &["generate", "--out", "db"], true);
    let before = fs::read(&output).unwrap();
    let doc: Value = serde_json::from_slice(&before).unwrap();
    assert_eq!(doc["openapi"], "3.1.0");
    assert_eq!(
        doc["components"]["schemas"]["User"]["properties"]["roles"]["items"]["$ref"],
        "#/components/schemas/Role"
    );
    run(dir, &["generate", "--out", "db"], true);
    assert_eq!(before, fs::read(&output).unwrap());
    fs::write(&output, "edited after generation").unwrap();
    run(
        dir,
        &["plugin", "remove", "@gondra/generator-openapi"],
        true,
    );
    run(dir, &["generate", "--out", "db"], false);
    assert_eq!(
        fs::read_to_string(&output).unwrap(),
        "edited after generation"
    );
    fs::write(&output, before).unwrap();
    run(dir, &["generate", "--out", "db"], true);
    assert!(!output.exists());
}
#[test]
fn signed_registry_backtracks_caches_and_retains_shared_dependencies() {
    let mut x = Fixture::new();
    let compat = ">=0.2.0, <1.0.0";
    x.release(
        "@test/style",
        "1.0.0",
        json!({}),
        compat,
        "openapi-components",
    );
    x.release(
        "@test/style",
        "2.0.0",
        json!({}),
        compat,
        "openapi-components",
    );
    x.release(
        "@test/api",
        "1.0.0",
        json!({"@test/style":"^1"}),
        compat,
        "openapi-components",
    );
    x.release(
        "@test/api",
        "1.1.0",
        json!({"@test/style":"^2"}),
        compat,
        "openapi-components",
    );
    x.release(
        "@test/api",
        "1.2.0",
        json!({}),
        ">=100.0.0",
        "openapi-components",
    );
    x.publish();
    x.cli(&["plugin", "add", "@test/style@1.0.0"], true);
    assert!(x
        .cli(&["plugin", "add", "@test/api@^1"], true)
        .contains("@test/api@1.0.0"));
    let saved = fs::read(x.project.join("gondra.plugins.lock")).unwrap();
    assert!(x
        .cli(&["plugin", "add", "@test/api@1.1.0"], false)
        .contains("satisf"));
    assert_eq!(
        saved,
        fs::read(x.project.join("gondra.plugins.lock")).unwrap()
    );
    x.cli(&["plugin", "remove", "@test/style"], true);
    assert!(x
        .cli(&["plugin", "list"], true)
        .contains("@test/style@1.0.0 (dependency)"));
    fs::rename(&x.registry, x.dir.path().join("disconnected")).unwrap();
    x.cli(&["plugin", "add", "@test/api@1.0.0", "--offline"], true);
    x.generate(true);
    let doc: Value = serde_json::from_slice(
        &fs::read(x.project.join("db/gondra-plugin.test.api.openapi.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        doc["components"]["schemas"]["User"]["properties"]["name"]["description"],
        "@test/style 1.0.0"
    );
    x.cli(&["plugin", "remove", "@test/api"], true);
    assert!(x
        .cli(&["plugin", "list"], true)
        .contains("No plugins installed"));
    x.generate(true);
    assert!(!x
        .project
        .join("db/gondra-plugin.test.api.openapi.json")
        .exists());
}
#[test]
fn invalid_signatures_checksums_metadata_and_cache_do_not_install() {
    let mut x = Fixture::new();
    let pkg = "@test/api";
    let hash = x.release(pkg, "1.0.0", json!({}), "*", "openapi-components");
    x.publish();
    let mut sig = fs::read(x.registry.join("index.sig")).unwrap();
    sig[0] = if sig[0] == b'a' { b'b' } else { b'a' };
    fs::write(x.registry.join("index.sig"), sig).unwrap();
    assert!(x.cli(&["plugin", "add", pkg], false).contains("signature"));
    x.publish();
    let path = x.registry.join(format!("packages/{hash}.json"));
    let blob = fs::read(&path).unwrap();
    fs::write(&path, "other").unwrap();
    assert!(x.cli(&["plugin", "add", pkg], false).contains("checksum"));
    assert!(!x.project.join("gondra.plugins.lock").exists());
    fs::write(path, blob).unwrap();
    let good = x.index.clone();
    x.index["packages"][pkg]["1.0.0"]["signature"] = json!("00".repeat(64));
    x.publish();
    assert!(x.cli(&["plugin", "add", pkg], false).contains("signature"));
    x.index = good.clone();
    x.index["packages"][pkg]["1.0.0"]["metadata"]["gondra"] = json!(">=0.1");
    x.publish();
    assert!(x.cli(&["plugin", "add", pkg], false).contains("metadata"));
    assert!(!x.project.join("gondra.plugins.lock").exists());
    x.index = good;
    x.publish();
    x.cli(&["plugin", "add", pkg], true);
    let cache = x.project.join(format!("package cache/objects/{hash}.json"));
    fs::write(&cache, "damaged").unwrap();
    assert!(x
        .cli(&["plugin", "add", pkg, "--offline"], false)
        .contains("checksum"));
    x.cli(&["plugin", "add", pkg], true);
    assert_eq!(hex::encode(Sha256::digest(fs::read(cache).unwrap())), hash);
}
#[test]
fn rejects_missing_versions_cycles_unapproved_kinds_and_executable_fields() {
    let mut x = Fixture::new();
    x.release(
        "@test/a",
        "1.0.0",
        json!({"@test/b":"*"}),
        "*",
        "openapi-components",
    );
    x.release(
        "@test/b",
        "1.0.0",
        json!({"@test/a":"*"}),
        "*",
        "openapi-components",
    );
    x.release("@test/shell", "1.0.0", json!({}), "*", "script");
    let hash = x.release(
        "@test/invalid",
        "1.0.0",
        json!({}),
        "*",
        "openapi-components",
    );
    let old = x.registry.join(format!("packages/{hash}.json"));
    let mut payload: Value = serde_json::from_slice(&fs::read(old).unwrap()).unwrap();
    payload["postinstall"] = json!("unsupported");
    let raw = serde_json::to_vec(&payload).unwrap();
    let hash = hex::encode(Sha256::digest(&raw));
    fs::write(x.registry.join(format!("packages/{hash}.json")), &raw).unwrap();
    x.index["packages"]["@test/invalid"]["1.0.0"]["sha256"] = json!(hash);
    x.index["packages"]["@test/invalid"]["1.0.0"]["signature"] =
        json!(hex::encode(x.key.sign(&raw).to_bytes()));
    x.publish();
    for (spec, error) in [
        ("@test/a", "cycle"),
        ("@test/nope", "absent"),
        ("@test/shell", "approved"),
        ("@test/invalid", "unknown field"),
        ("@test/a@=7.0.0", "satisf"),
        ("@test/../x", "invalid plugin name"),
    ] {
        assert!(
            x.cli(&["plugin", "add", spec], false).contains(error),
            "{spec}"
        );
    }
    assert!(!x.project.join("gondra.plugins.lock").exists());
}

#[test]
fn concurrent_installs_and_a_clean_checkout_restore_complete_lockfiles() {
    let mut x = Fixture::new();
    x.release("@test/one", "1.0.0", json!({}), "*", "openapi-components");
    x.release("@test/two", "1.0.0", json!({}), "*", "openapi-components");
    x.publish();
    std::thread::scope(|scope| {
        for name in ["@test/one", "@test/two"] {
            let project = &x.project;
            scope.spawn(move || {
                run(project, &["plugin", "add", name], true);
            });
        }
    });
    let lock: Value =
        serde_json::from_slice(&fs::read(x.project.join("gondra.plugins.lock")).unwrap()).unwrap();
    assert_eq!(lock["roots"].as_object().unwrap().len(), 2);
    let second = x.dir.path().join("fresh checkout");
    fs::create_dir(&second).unwrap();
    for file in ["gondra.toml", "gondra.plugins.lock", "schema.gondra"] {
        fs::copy(x.project.join(file), second.join(file)).unwrap();
    }
    // Restoration is driven by the signed exact objects pinned in the lock.
    fs::remove_file(x.registry.join("index.json")).unwrap();
    run(&second, &["generate", "--out", "db"], true);
    for name in ["one", "two"] {
        assert!(second
            .join(format!("db/gondra-plugin.test.{name}.openapi.json"))
            .is_file());
    }
}

#[test]
fn interrupted_output_writes_recover_without_claiming_paths_outside_the_output() {
    let p = tempdir().unwrap();
    let dir = p.path();
    schema(dir);
    run(dir, &["plugin", "add", "@gondra/generator-openapi"], true);
    run(dir, &["generate", "--out", "db"], true);
    let output = "gondra-plugin.gondra.generator-openapi.openapi.json";
    let owned = dir.join("db/.gondra-plugin-outputs.json");
    let name = "@gondra/generator-openapi";
    let mut journal: Value = serde_json::from_slice(&fs::read(&owned).unwrap()).unwrap();
    fs::write(dir.join("schema.gondra"), "model Changed { id Int @id }").unwrap();
    run(dir, &["generate", "--out", "expected"], true);
    let next = fs::read(dir.join("expected").join(output)).unwrap();
    let hash = hex::encode(Sha256::digest(&next));
    journal[name].as_array_mut().unwrap().push(json!(hash));
    fs::write(&owned, serde_json::to_vec(&journal).unwrap()).unwrap();
    fs::write(dir.join("db").join(output), &next).unwrap();
    run(dir, &["generate", "--out", "db"], true);
    let stable: Value = serde_json::from_slice(&fs::read(&owned).unwrap()).unwrap();
    assert_eq!(stable[name], json!([hash]));
    let foreign = dir.join("outside.txt");
    fs::write(&foreign, "keep me").unwrap();
    let mut poisoned = stable;
    poisoned["../../outside.txt"] = json!([hex::encode(Sha256::digest(b"keep me"))]);
    fs::write(&owned, serde_json::to_vec(&poisoned).unwrap()).unwrap();
    assert!(run(dir, &["generate", "--out", "db"], false).contains("invalid plugin name"));
    assert_eq!(fs::read_to_string(foreign).unwrap(), "keep me");
}

#[cfg(unix)]
#[test]
fn generation_refuses_symlinks_at_owned_document_paths() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    schema(dir);
    run(dir, &["plugin", "add", "@gondra/generator-openapi"], true);
    run(dir, &["generate", "--out", "db"], true);
    let owned = dir.join("db/gondra-plugin.gondra.generator-openapi.openapi.json");
    let foreign = dir.join("foreign.json");
    fs::rename(&owned, &foreign).unwrap();
    let original = fs::read(&foreign).unwrap();
    std::os::unix::fs::symlink(&foreign, &owned).unwrap();
    assert!(run(dir, &["generate", "--out", "db"], false).contains("regular generated file"));
    assert_eq!(fs::read(&foreign).unwrap(), original);
}
