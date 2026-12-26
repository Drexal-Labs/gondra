mod seed;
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
    pub project: Project,
    pub paths: Paths,
    pub studio: Studio,
    pub compiler: Compiler,
    pub plugins: crate::plugins::PluginConfig,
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
    pub provider: Option<String>,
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

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Project {
    pub name: Option<String>,
    pub module: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Studio {
    pub port: Option<u16>,
    pub write: Option<bool>,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Compiler {
    pub gofmt: Option<String>,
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
        if !key
            .bytes()
            .next()
            .is_some_and(|b| b == b'_' || b.is_ascii_alphabetic())
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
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
            if !patch.is_table() {
                return Err("configuration environment must be a table".into());
            }
            overlay(&mut values, patch.clone());
        } else if environment != "development" {
            return Err(format!("unknown Gondra environment {environment:?}").into());
        }
    } else if environment != "development" {
        return Err(format!("unknown Gondra environment {environment:?}").into());
    }
    // Defer secrets until connection time; offline schema commands only need numeric/Boolean settings.
    for (section, key, is_bool) in [
        ("studio", "port", false),
        ("studio", "write", true),
        ("pool", "min_conns", false),
        ("pool", "max_conns", false),
        ("logging", "queries", true),
        ("logging", "slow_query_ms", false),
    ] {
        if let Some(v) = values.get_mut(section).and_then(|s| s.get_mut(key)) {
            if let Some(raw) = v.as_str() {
                let resolved = expand(raw)?;
                *v = if is_bool {
                    Value::Boolean(
                        resolved
                            .parse()
                            .map_err(|_| format!("{section}.{key} must be a boolean"))?,
                    )
                } else {
                    Value::Integer(
                        resolved
                            .parse()
                            .map_err(|_| format!("{section}.{key} must be an integer"))?,
                    )
                };
            }
        }
    }
    let mut config: Config = values
        .try_into()
        .map_err(|_| "invalid setting or value type in gondra.toml; see docs/configuration.md")?;
    let absolute = fs::canonicalize(&file)?;
    env::set_var("GONDRA_CONFIG", &absolute);
    config.base = parent(&absolute).to_owned();
    if config
        .database
        .provider
        .as_deref()
        .map(expand)
        .transpose()?
        .as_deref()
        .is_some_and(|p| p != "postgresql")
    {
        return Err("database.provider must be postgresql".into());
    }
    for (name, value) in [
        ("project.name", &config.project.name),
        ("project.module", &config.project.module),
        ("project.version", &config.project.version),
        ("database.url", &config.database.url),
        ("paths.schema", &config.paths.schema),
        ("paths.client", &config.paths.client),
        ("paths.migrations", &config.paths.migrations),
        ("seed.package", &config.seed.package),
        ("compiler.gofmt", &config.compiler.gofmt),
    ] {
        if value
            .as_deref()
            .is_some_and(|v| v.trim().is_empty() || v.contains('\0'))
        {
            return Err(format!("{name} must be a nonempty string").into());
        }
    }
    if config
        .project
        .description
        .as_deref()
        .is_some_and(|s| s.contains('\0'))
    {
        return Err("project.description cannot contain NUL".into());
    }
    if let Some(v) = &config.project.version {
        semver::Version::parse(v).map_err(|_| "project.version must be a semantic version")?;
    }
    if config.pool.max_conns == Some(0)
        || config.pool.max_conns.unwrap_or(0) > i32::MAX as u32
        || config.pool.min_conns.unwrap_or(0) > i32::MAX as u32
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
    pub fn gofmt(&self) -> Result<PathBuf> {
        let formatter = PathBuf::from(expand(self.compiler.gofmt.as_deref().unwrap_or("gofmt"))?);
        if formatter.as_os_str().is_empty() {
            return Err("compiler.gofmt must name an executable".into());
        }
        Ok(if formatter.components().count() > 1 {
            self.base.join(formatter)
        } else {
            formatter
        })
    }

    pub fn path(&self, value: Option<&str>) -> Result<Option<PathBuf>> {
        value
            .map(|s| expand(s).map(|p| self.base.join(p)))
            .transpose()
    }
    pub fn db_env(&self, key: &str) -> Result<()> {
        if env::var_os(key).is_none_or(|v| v.is_empty()) {
            if let Some(ref source) = self.database.url {
                let url = expand(source)?;
                if url.is_empty() {
                    return Err(
                        "database.url resolved to an empty PostgreSQL connection string".into(),
                    );
                }
                env::set_var(key, url);
            }
        }
        Ok(())
    }
    pub fn seed_with_output(&self, key: &str, default_base: &Path, quiet: bool) -> Result<()> {
        self.db_env(key)?;
        let (dir, package) = if let Some(p) = &self.seed.package {
            (&self.base as &Path, expand(p)?)
        } else {
            (default_base, "./seed".into())
        };
        if package.starts_with('-') || package.is_empty() {
            return Err("seed.package must be a Go package path".into());
        }
        seed::run(dir, &package, &env::var(key).unwrap_or_default(), quiet)
    }
}
