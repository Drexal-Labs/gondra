//! Signed, data-only plugins. All package bytes are inert JSON consumed by
//! approved generators built into this executable.
mod generate;
mod registry;
mod resolve;

use super::Result;
use ed25519_dalek::{Signature, VerifyingKey};
use gondra::schema::Schema;
use semver::{Version, VersionReq};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const LOCK: &str = "gondra.plugins.lock";
const MAX_INDEX: usize = 4 * 1024 * 1024;
const MAX_PACKAGE: usize = 1024 * 1024;
const APPROVED: &str = "openapi-components";

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginConfig {
    pub registry: Option<String>,
    pub public_key: Option<String>,
    pub cache: Option<String>,
}

type Requirements = BTreeMap<String, VersionReq>;
type Selection = BTreeMap<String, Locked>;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Metadata {
    kind: String,
    gondra: VersionReq,
    #[serde(default)]
    dependencies: Requirements,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Release {
    metadata: Metadata,
    sha256: String,
    signature: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Locked {
    version: Version,
    release: Release,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Lockfile {
    format: u8,
    roots: Requirements,
    packages: Selection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    name: String,
    version: Version,
    metadata: Metadata,
    title: String,
    #[serde(default)]
    descriptions: BTreeMap<String, String>,
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn valid_name(name: &str) -> Result<()> {
    fn segment(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 60
            && s.as_bytes()[0].is_ascii_lowercase()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    }
    if name
        .strip_prefix('@')
        .and_then(|s| s.split_once('/'))
        .is_some_and(|(a, b)| segment(a) && segment(b))
    {
        return Ok(());
    }
    Err(format!("invalid plugin name {name:?}; expected @scope/name using lowercase letters, digits, or hyphens").into())
}

fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let mut data = Vec::new();
    file.take((limit + 1) as u64).read_to_end(&mut data)?;
    if data.len() > limit {
        return Err(format!("{} exceeds the size limit", path.display()).into());
    }
    Ok(data)
}
fn load_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&read_limited(path, MAX_INDEX)?)
        .map_err(|e| format!("invalid {}: {e}", path.display()))?)
}
fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or("file has no parent")?;
    fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(data)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}
fn write_json<T: Serialize>(path: &Path, v: &T) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(v)?;
    bytes.push(b'\n');
    atomic(path, &bytes)
}
fn guard(path: &Path) -> Result<File> {
    fs::create_dir_all(path.parent().ok_or("lock has no parent")?)?;
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    f.lock()?;
    Ok(f)
}
fn load_lock(base: &Path) -> Result<Lockfile> {
    let path = base.join(LOCK);
    if !path.try_exists()? {
        return Ok(Lockfile {
            format: 1,
            roots: Requirements::new(),
            packages: Selection::new(),
        });
    }
    let lock: Lockfile = load_json(&path)?;
    if lock.format != 1 {
        return Err("unsupported plugin lockfile format".into());
    }
    resolve::validate_lock(&lock)?;
    Ok(lock)
}
fn signature(key: &VerifyingKey, raw: &[u8], sig: &str) -> Result<()> {
    let value = hex::decode(sig).map_err(|_| "invalid plugin signature encoding")?;
    let sig = Signature::from_slice(&value).map_err(|_| "invalid plugin signature length")?;
    key.verify_strict(raw, &sig)
        .map_err(|_| "plugin signature verification failed".into())
}

fn report(lock: &Lockfile) -> (String, Value) {
    let mut lines = Vec::new();
    let packages:Vec<_>=lock.packages.iter().map(|(name,p)|{
        let direct=lock.roots.contains_key(name);
        lines.push(format!("{name}@{} ({})",p.version,if direct{"direct"}else{"dependency"}));
        json!({"name":name,"version":p.version,"kind":p.release.metadata.kind,"direct":direct,"sha256":p.release.sha256})
    }).collect();
    (
        if lines.is_empty() {
            "No plugins installed.".into()
        } else {
            lines.join("\n")
        },
        json!({"plugins":packages}),
    )
}
pub fn list(base: &Path) -> Result<(String, Value)> {
    Ok(report(&load_lock(base)?))
}

pub fn add(
    base: &Path,
    config: &PluginConfig,
    spec: &str,
    offline: bool,
) -> Result<(String, Value)> {
    let (name, req) = resolve::parse_spec(spec)?;
    let _project = guard(&base.join(".gondra/plugins.lock"))?;
    let mut current = load_lock(base)?;
    let registry = registry::Registry::new(base, config)?;
    let index = registry.index(offline)?;
    current.roots.insert(name.clone(), req);
    let selected = resolve::select(&index, &current, &name)?;
    for (id, version) in &selected {
        registry.package(id, version, offline)?;
    }
    current.packages = selected;
    write_json(&base.join(LOCK), &current)?;
    Ok(report(&current))
}

pub fn remove(base: &Path, name: &str) -> Result<(String, Value)> {
    valid_name(name)?;
    let _project = guard(&base.join(".gondra/plugins.lock"))?;
    let mut lock = load_lock(base)?;
    if lock.roots.remove(name).is_none() {
        return Err(format!("{name} is not a directly installed plugin").into());
    }
    let needed = resolve::reachable(&lock)?;
    lock.packages.retain(|name, _| needed.contains(name));
    write_json(&base.join(LOCK), &lock)?;
    Ok(report(&lock))
}

pub fn generate(base: &Path, config: &PluginConfig, schema: &Schema, out: &Path) -> Result<()> {
    if !base.join(LOCK).try_exists()? && !out.join(generate::OWNED).try_exists()? {
        return Ok(());
    }
    let _project = guard(&base.join(".gondra/plugins.lock"))?;
    let lock = load_lock(base)?;
    let mut documents = BTreeMap::new();
    if !lock.packages.is_empty() {
        let registry = registry::Registry::new(base, config)?;
        let mut packages = BTreeMap::new();
        for (name, selected) in &lock.packages {
            packages.insert(name.clone(), registry.package(name, selected, false)?);
        }
        for name in lock.roots.keys() {
            let data = generate::document(schema, name, &packages, &lock)?;
            documents.insert(name.clone(), data);
        }
    }
    generate::reconcile(out, documents)
}
