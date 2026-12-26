use super::{parent, Result};
use serde::Deserialize;
use std::{
    env, fs,
    path::{Path, PathBuf},
};
use toml::Value;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    pub paths: Paths,
    pub database: Database,
    pub seed: Seed,
    pub logging: Logging,
    pub pool: Pool,
    #[serde(skip)]
    pub base: PathBuf,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Paths {
    pub schema: Option<String>,
    pub client: Option<String>,
    pub migrations: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Database {
    pub url: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Seed {
    pub package: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Logging {
    queries: Option<bool>,
    slow_query_ms: Option<u64>,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Pool {
    max_conns: Option<u32>,
    min_conns: Option<u32>,
}

fn overlay(target: &mut Value, patch: Value) {
    if let (Some(a), Some(b)) = (target.as_table_mut(), patch.as_table()) {
        for (k, v) in b {
            if let Some(old) = a.get_mut(k) {
                overlay(old, v.clone())
            } else {
                a.insert(k.clone(), v.clone());
            }
        }
    } else {
        *target = patch;
    }
}
pub fn expand(source: &str) -> Result<String> {
    let mut value = String::new();
    let mut rest = source;
    while let Some((prefix, tail)) = rest.split_once("${") {
        value.push_str(prefix);
        let (key, after) = tail
            .split_once('}')
            .ok_or("unterminated environment variable in gondra.toml")?;
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err("invalid environment variable name in gondra.toml".into());
        }
        value.push_str(
            &env::var(key).map_err(|_| format!("set {key} for the selected Gondra environment"))?,
        );
        rest = after;
    }
    value.push_str(rest);
    Ok(value)
}
pub fn load(path: Option<&Path>, environment: Option<&str>, initializing: bool) -> Result<Config> {
    let selected = path
        .map(Path::to_path_buf)
        .or_else(|| env::var_os("GONDRA_CONFIG").map(PathBuf::from));
    let explicit = selected.is_some();
    let file = selected.unwrap_or_else(|| PathBuf::from("gondra.toml"));
    let environment = environment
        .map(str::to_owned)
        .or_else(|| env::var("GONDRA_ENV").ok())
        .unwrap_or_else(|| "development".into());
    env::set_var("GONDRA_ENV", &environment);
    if !file.exists() && (!explicit || initializing) {
        let base = env::current_dir()?.join(parent(&file));
        return Ok(Config {
            base,
            ..Default::default()
        });
    }
    let content = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    // Diagnostics avoid echoing lines of configuration that may hold credentials.
    let mut values: Value = toml::from_str(&content).map_err(|e: toml::de::Error| {
        format!(
            "{}: invalid TOML near byte {}",
            file.display(),
            e.span().map_or(0, |s| s.start)
        )
    })?;
    let root = values.as_table_mut().ok_or("expected a TOML table")?;
    if let Some(overrides) = root.remove("environments") {
        let profiles = overrides.as_table().ok_or("environments must be a table")?;
        if let Some(patch) = profiles.get(&environment) {
            overlay(&mut values, patch.clone());
        }
    }
    let mut config: Config = values
        .try_into()
        .map_err(|_| "invalid setting or value type in gondra.toml; see docs/configuration.md")?;
    let absolute = fs::canonicalize(&file)?;
    env::set_var("GONDRA_CONFIG", &absolute);
    config.base = parent(&absolute).to_owned();
    if config.pool.max_conns == Some(0)
        || config
            .pool
            .min_conns
            .zip(config.pool.max_conns)
            .is_some_and(|(min, max)| min > max)
    {
        return Err("invalid pool limits".into());
    }
    Ok(config)
}
impl Config {
    pub fn path(&self, value: Option<&str>) -> Result<Option<PathBuf>> {
        value
            .map(|s| expand(s).map(|p| self.base.join(p)))
            .transpose()
    }
    pub fn db_env(&self, key: &str) -> Result<()> {
        if env::var_os(key).is_none() {
            if let Some(ref source) = self.database.url {
                env::set_var(key, expand(source)?);
            }
        }
        Ok(())
    }
    pub fn seed(&self, key: &str, default_base: &Path) -> Result<()> {
        self.db_env(key)?;
        let (dir, package) = if let Some(ref p) = self.seed.package {
            (&self.base as &Path, expand(p)?)
        } else {
            (default_base, "./seed".into())
        };
        if package.starts_with('-') || package.is_empty() {
            return Err("seed.package must be a Go package path".into());
        }
        // Forward seed output to stderr, preserving streaming output and valid
        // machine-readable CLI stdout on all supported operating systems.
        let mut child = std::process::Command::new("go")
            .current_dir(dir)
            .args(["run", &package])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("starting Go seed: {e}"))?;
        let mut out = child.stdout.take().ok_or("could not read Go seed output")?;
        let forwarded = std::io::copy(&mut out, &mut std::io::stderr().lock());
        let status = child.wait()?;
        forwarded?;
        if !status.success() {
            return Err(format!("Go seed failed ({status})").into());
        }
        Ok(())
    }
}
