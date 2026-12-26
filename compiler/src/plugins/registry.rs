use super::*;
use std::time::Duration;

const BUILTIN_INDEX: &[u8] = include_bytes!("bundled/index.json");
const BUILTIN_KEY: &str = include_str!("bundled/public-key.hex");
const BUILTIN_SIG: &str = include_str!("bundled/index.sig");
const BUILTIN_PACKAGE: &[u8] = include_bytes!("bundled/openapi.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Index {
    format: u8,
    pub(super) packages: BTreeMap<String, BTreeMap<Version, Release>>,
}
enum Source {
    Embedded,
    Directory(PathBuf),
    Https(String),
}
pub(super) struct Registry {
    source: Source,
    key: VerifyingKey,
    cache: PathBuf,
    index_dir: PathBuf,
}

impl Registry {
    pub(super) fn new(base: &Path, config: &PluginConfig) -> Result<Self> {
        let (source, identity, key) = match (&config.registry, &config.public_key) {
            (None, None) => (
                Source::Embedded,
                "bundled".to_string(),
                BUILTIN_KEY.trim().to_string(),
            ),
            (Some(loc), Some(key)) => {
                let loc = super::super::config::expand(loc)?;
                let key = super::super::config::expand(key)?;
                if loc.starts_with("https://") {
                    let uri: ureq::http::Uri = loc
                        .parse()
                        .map_err(|_| "invalid HTTPS plugin registry URL")?;
                    if uri.authority().is_none()
                        || uri.authority().is_some_and(|a| a.as_str().contains('@'))
                        || uri.query().is_some()
                        || loc.contains('#')
                    {
                        return Err(
                            "use a registry URL without credentials, query, or fragment".into()
                        );
                    }
                    let loc = loc.trim_end_matches('/').to_owned();
                    (Source::Https(loc.clone()), loc, key)
                } else {
                    if loc.is_empty() || loc.contains("://") {
                        return Err(
                            "plugins.registry must be an HTTPS URL or a local directory".into()
                        );
                    }
                    let dir = base.join(loc);
                    (
                        Source::Directory(dir.clone()),
                        dir.to_string_lossy().into_owned(),
                        key,
                    )
                }
            }
            _ => return Err(
                "an external plugin registry requires both plugins.registry and plugins.public_key"
                    .into(),
            ),
        };
        let raw: [u8; 32] = hex::decode(key.trim())
            .ok()
            .and_then(|k| k.try_into().ok())
            .ok_or("plugins.public_key must be a 32-byte hex Ed25519 public key")?;
        if !matches!(source, Source::Embedded) && hex::encode(raw) == BUILTIN_KEY.trim() {
            return Err(
                "external registries require their own independently pinned public key".into(),
            );
        }
        let trust =
            VerifyingKey::from_bytes(&raw).map_err(|_| "invalid plugin verification key")?;
        let cache = match &config.cache {
            Some(s) => base.join(super::super::config::expand(s)?),
            None => base.join(".gondra/cache/plugins"),
        };
        let index_dir = cache.join("indices").join(digest(
            format!("{identity}\n{}", hex::encode(raw)).as_bytes(),
        ));
        Ok(Self {
            source,
            key: trust,
            cache,
            index_dir,
        })
    }
    fn fetch(&self, name: &str, limit: usize) -> Result<Vec<u8>> {
        match &self.source {
            Source::Embedded => match name {
                "index.json" => Ok(BUILTIN_INDEX.to_vec()),
                "index.sig" => Ok(BUILTIN_SIG.as_bytes().to_vec()),
                _ if name == format!("packages/{}.json", digest(BUILTIN_PACKAGE)) => {
                    Ok(BUILTIN_PACKAGE.to_vec())
                }
                _ => Err("package is absent from the embedded registry".into()),
            },
            Source::Directory(dir) => read_limited(&dir.join(name), limit),
            Source::Https(root) => {
                let agent = ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(20)))
                    .max_redirects(0)
                    .build()
                    .new_agent();
                let mut resp = agent
                    .get(&format!("{root}/{name}"))
                    .call()
                    .map_err(|e| format!("could not fetch plugin registry {name}: {e}"))?;
                if !resp.status().is_success() {
                    return Err(
                        format!("registry returned HTTP {} for {name}", resp.status()).into(),
                    );
                }
                Ok(resp
                    .body_mut()
                    .with_config()
                    .limit(limit as u64)
                    .read_to_vec()?)
            }
        }
    }
    pub(super) fn index(&self, offline: bool) -> Result<Index> {
        #[derive(Deserialize, Serialize)]
        #[serde(deny_unknown_fields)]
        struct Snapshot {
            raw: String,
            sig: String,
        }
        let path = self.index_dir.join("snapshot.json");
        let index = if offline && !matches!(self.source, Source::Embedded) {
            if !path.try_exists()? {
                return Err("no verified registry index is cached for offline installation".into());
            }
            let data = read_limited(&path, MAX_INDEX * 3)?;
            serde_json::from_slice::<Snapshot>(&data)?
        } else {
            Snapshot {
                raw: String::from_utf8(self.fetch("index.json", MAX_INDEX)?)?,
                sig: String::from_utf8(self.fetch("index.sig", 1024)?)?,
            }
        };
        signature(&self.key, index.raw.as_bytes(), index.sig.trim())
            .map_err(|e| format!("registry index: {e}"))?;
        let catalog: Index = serde_json::from_str(&index.raw)?;
        if catalog.format != 1 {
            return Err("unsupported plugin registry format".into());
        }
        for (name, versions) in &catalog.packages {
            valid_name(name)?;
            for r in versions.values() {
                validate_hash(&r.sha256)?;
                for dep in r.metadata.dependencies.keys() {
                    valid_name(dep)?
                }
            }
        }
        if !offline && !matches!(self.source, Source::Embedded) {
            write_json(&path, &index)?
        }
        Ok(catalog)
    }
    pub(super) fn package(&self, name: &str, locked: &Locked, offline: bool) -> Result<Package> {
        let release = &locked.release;
        validate_hash(&release.sha256)?;
        if release.metadata.kind != APPROVED
            || !release
                .metadata
                .gondra
                .matches(&Version::parse(env!("CARGO_PKG_VERSION"))?)
        {
            return Err(format!(
                "unsupported or incompatible plugin {name}@{}",
                locked.version
            )
            .into());
        }
        let path = self
            .cache
            .join("objects")
            .join(format!("{}.json", release.sha256));
        let mut cached = false;
        let artifact = format!("packages/{}.json", release.sha256);
        let raw = if path.try_exists()? {
            let bytes = read_limited(&path, MAX_PACKAGE)?;
            if digest(&bytes) == release.sha256 {
                cached = true;
                bytes
            } else if offline && !matches!(self.source, Source::Embedded) {
                return Err(format!(
                    "checksum mismatch in offline cache for {name}@{}",
                    locked.version
                )
                .into());
            } else {
                self.fetch(&artifact, MAX_PACKAGE)?
            }
        } else {
            if offline && !matches!(self.source, Source::Embedded) {
                return Err(
                    format!("offline cache does not contain {name}@{}", locked.version).into(),
                );
            }
            self.fetch(&artifact, MAX_PACKAGE)?
        };
        if digest(&raw) != release.sha256 {
            return Err(format!(
                "checksum mismatch for {name}@{} in registry",
                locked.version
            )
            .into());
        }
        signature(&self.key, &raw, &release.signature)
            .map_err(|e| format!("{name}@{}: {e}", locked.version))?;
        let pkg: Package =
            serde_json::from_slice(&raw).map_err(|e| format!("invalid package {name}: {e}"))?;
        if pkg.name != name || pkg.version != locked.version || pkg.metadata != release.metadata {
            return Err(
                format!("signed package metadata differs from the registry for {name}").into(),
            );
        }
        if pkg.title.trim().is_empty() {
            return Err(format!("{name} must declare a document title").into());
        }
        if !cached {
            atomic(&path, &raw)?
        }
        Ok(pkg)
    }
}
fn validate_hash(hash: &str) -> Result<()> {
    if hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Ok(());
    }
    Err("invalid SHA-256 digest in plugin metadata".into())
}
