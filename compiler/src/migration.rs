//! Migration history and catalog changes share a PostgreSQL transaction and advisory lock.
pub mod catalog;
mod plan;
mod pull;

use self::catalog::{Catalog, Result};
use crate::{postgres::ddl, schema::Schema};
use ::postgres::{Client, Transaction};
use postgres_native_tls::MakeTlsConnector;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

const HISTORY: &str = "_gondra_migrations";
#[derive(serde::Serialize, serde::Deserialize)]
struct Manifest {
    target: Catalog,
    sql_sha256: String,
}
struct Migration {
    name: String,
    sql: String,
    target: Catalog,
    checksum: String,
}
fn hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn migrations(dir: &Path) -> Result<Vec<Migration>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if !entry.file_type()?.is_dir() {
            return Err(format!("unexpected migration entry {}", entry.path().display()).into());
        }
        paths.push(entry.path());
    }
    paths.sort();
    let mut result = Vec::new();
    for (n, path) in paths.into_iter().enumerate() {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid migration name")?
            .to_owned();
        if !name.starts_with(&format!("{:06}_", n + 1)) {
            return Err(format!("migration sequence gap at {name}").into());
        }
        let sql = fs::read_to_string(path.join("migration.sql"))?;
        let bytes = fs::read(path.join("schema.json"))?;
        let manifest: Manifest = serde_json::from_slice(&bytes)?;
        if hex(sql.as_bytes()) != manifest.sql_sha256 {
            return Err(format!("migration SQL checksum mismatch in {name}").into());
        }
        result.push(Migration {
            name,
            sql,
            target: manifest.target,
            checksum: hex(&bytes),
        });
    }
    Ok(result)
}

fn write_migration(
    dir: &Path,
    seq: usize,
    label: &str,
    sql: &str,
    target: &Catalog,
) -> Result<PathBuf> {
    if label.is_empty()
        || label.len() > 80
        || !label
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return Err(
            "migration name must contain 1–80 letters, digits, dashes or underscores".into(),
        );
    }
    let path = dir.join(format!("{seq:06}_{label}"));
    let stage = tempfile::Builder::new()
        .prefix(".gondra-")
        .tempdir_in(dir)?;
    fs::write(stage.path().join("migration.sql"), sql)?;
    let manifest = Manifest {
        target: target.clone(),
        sql_sha256: hex(sql.as_bytes()),
    };
    fs::write(
        stage.path().join("schema.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    fs::rename(stage.path(), &path)?;
    Ok(path)
}

pub fn connect_unlocked(env: &str) -> Result<Client> {
    let dsn =
        std::env::var(env).map_err(|_| format!("set {env} to a PostgreSQL connection URL"))?;
    let tls = MakeTlsConnector::new(native_tls::TlsConnector::new()?);
    Ok(Client::connect(&dsn, tls)?)
}

pub fn connection(env: &str) -> Result<Client> {
    let mut client = connect_unlocked(env)?;
    // One session owns the lock across all migration transactions. PostgreSQL
    // releases it on disconnect, including when the CLI is interrupted.
    client.query_one("SELECT pg_advisory_lock(hashtextextended(current_database() || '/' || current_schema(), 741934))", &[])?;
    Ok(client)
}

fn begin(client: &mut Client) -> Result<Transaction<'_>> {
    let mut tx = client.transaction()?;
    let schema = catalog::namespace(&mut tx)?;
    catalog::set_namespace(&mut tx, &schema)?;

    Ok(tx)
}

fn history(tx: &mut Transaction) -> Result<Vec<(String, String)>> {
    let exists: bool = tx
        .query_one(
            "SELECT to_regclass(format('%I.%I', current_schema(), $1::text)) IS NOT NULL",
            &[&HISTORY],
        )?
        .get(0);
    if !exists {
        return Ok(Vec::new());
    }
    Ok(tx
        .query(
            "SELECT name, checksum FROM _gondra_migrations ORDER BY name",
            &[],
        )?
        .into_iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
}

fn verified_prefix(tx: &mut Transaction, files: &[Migration]) -> Result<usize> {
    let applied = history(tx)?;
    for (index, (name, checksum)) in applied.iter().enumerate() {
        let file = files
            .get(index)
            .ok_or_else(|| format!("missing applied migration {name}"))?;
        if *name != file.name || *checksum != file.checksum {
            return Err(format!("migration history mismatch at {name}").into());
        }
    }
    Ok(applied.len())
}

fn verify(tx: &mut Transaction, files: &[Migration]) -> Result<usize> {
    let applied = verified_prefix(tx, files)?;
    let empty = Catalog::default();
    let expected = applied
        .checked_sub(1)
        .map(|last| &files[last].target)
        .unwrap_or(&empty);
    if &catalog::read(tx)? != expected {
        return Err("schema drift: PostgreSQL differs from the recorded migration history (use db pull or migrate diff to inspect)".into());
    }
    Ok(applied)
}

fn ensure_history(tx: &mut Transaction) -> Result<()> {
    tx.batch_execute("CREATE TABLE IF NOT EXISTS _gondra_migrations (name text PRIMARY KEY, checksum text NOT NULL, applied_at timestamptz NOT NULL DEFAULT now())")?;
    Ok(())
}
fn apply(tx: &mut Transaction, file: &Migration) -> Result<()> {
    ensure_history(tx)?;
    tx.batch_execute(&file.sql)
        .map_err(|e| format!("applying {}: {}", file.name, db_error(&e)))?;
    if catalog::read(tx)? != file.target {
        return Err(format!("{} did not produce its recorded schema", file.name).into());
    }
    tx.execute(
        "INSERT INTO _gondra_migrations(name,checksum) VALUES ($1,$2)",
        &[&file.name, &file.checksum],
    )?;
    Ok(())
}

fn deploy(client: &mut Client, files: &[Migration], from: usize, allow: bool) -> Result<()> {
    let empty = Catalog::default();
    let mut previous = if from == 0 {
        &empty
    } else {
        &files[from - 1].target
    };
    for file in &files[from..] {
        plan::diff(previous, &file.target)?.require_consent(allow)?;
        let mut tx = begin(client)?;
        apply(&mut tx, file)?;
        tx.commit()?;
        previous = &file.target;
    }
    Ok(())
}

pub fn db_error(error: &::postgres::Error) -> String {
    match error.as_db_error() {
        Some(e) => format!("{} ({})", e.message(), e.code().code()),
        None => error.to_string(),
    }
}

pub enum Operation<'a> {
    Dev { name: &'a str, allow: bool },
    Deploy { allow: bool },
    Status,
    History,
    Resolve { name: &'a str, applied: bool },
    Rollback { name: &'a str, allow: bool },
    Diff,
    Reset,
    Push { allow: bool, preview: bool },
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiffSource {
    Database,
    Schema,
    History,
}

pub fn diff(schema: &Schema, dir: &Path, from: DiffSource, to: DiffSource) -> Result<String> {
    if from == to {
        return Err("diff requires two different sources".into());
    }
    let mut client = connection(&schema.datasource_env)?;
    let mut tx = begin(&mut client)?;
    let mut read = |source| -> Result<Catalog> {
        match source {
            DiffSource::Database => catalog::read(&mut tx),
            DiffSource::Schema => catalog::desired(&mut tx, &ddl(schema)?),
            DiffSource::History => Ok(migrations(dir)?.pop().map(|f| f.target).unwrap_or_default()),
        }
    };
    let changes = plan::diff(&read(from)?, &read(to)?)?;
    Ok(if changes.is_empty() {
        "Schema is up to date.".into()
    } else {
        changes.sql()
    })
}

fn resolve(tx: &mut Transaction, files: &[Migration], name: &str, applied: bool) -> Result<String> {
    let count = verified_prefix(tx, files)?;
    let index = if applied {
        count
    } else {
        count
            .checked_sub(1)
            .ok_or("there is no applied migration to mark rolled back")?
    };
    let file=files.get(index).filter(|f|f.name==name).ok_or("resolve must name the next pending migration (--applied) or the latest applied migration (--rolled-back)")?;
    let empty = Catalog::default();
    let expected = if applied {
        &file.target
    } else {
        index
            .checked_sub(1)
            .map(|i| &files[i].target)
            .unwrap_or(&empty)
    };
    if catalog::read(tx)? != *expected {
        return Err(
            "resolve refused: live catalog does not match the requested migration boundary".into(),
        );
    }
    if applied {
        ensure_history(tx)?;
        tx.execute(
            "INSERT INTO _gondra_migrations(name,checksum) VALUES ($1,$2)",
            &[&name, &file.checksum],
        )?;
    } else {
        tx.execute(
            "DELETE FROM _gondra_migrations WHERE name=$1 AND checksum=$2",
            &[&name, &file.checksum],
        )?;
    }
    Ok(format!(
        "Marked {name} {}",
        if applied { "applied" } else { "rolled back" }
    ))
}

pub fn run(schema: &Schema, dir: &Path, op: Operation<'_>) -> Result<String> {
    let _file_lock = if matches!(op, Operation::Dev { .. }) {
        fs::create_dir_all(dir)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join(".gondra.lock"))?;
        lock.lock()?;
        Some(lock)
    } else {
        None
    };
    let mut client = connection(&schema.datasource_env)?;
    let mut tx = begin(&mut client)?;
    match op {
        Operation::Diff | Operation::Push { .. } => {
            let live = catalog::read(&mut tx)?;
            let target = catalog::desired(&mut tx, &ddl(schema)?)?;
            let changes = plan::diff(&live, &target)?;
            let sql = changes.sql();
            if let Operation::Push {
                allow,
                preview: false,
            } = op
            {
                changes.require_consent(allow)?;
                tx.batch_execute(&sql)?;
                if catalog::read(&mut tx)? != target {
                    return Err("db push produced an unexpected schema; changes rolled back".into());
                }
                tx.commit()?;
            }
            return Ok(if changes.is_empty() {
                "Schema is up to date.".into()
            } else {
                sql
            });
        }
        _ => (),
    }
    if matches!(op, Operation::History) {
        if history(&mut tx)?.is_empty() {
            return Ok("No applied migrations.".into());
        }
        let entries=tx.query("SELECT name,checksum,to_char(applied_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS') FROM _gondra_migrations ORDER BY name",&[])?;
        return Ok(entries
            .iter()
            .map(|r| {
                format!(
                    "{} {} UTC {}",
                    r.get::<_, String>(0),
                    r.get::<_, String>(2),
                    r.get::<_, String>(1)
                )
            })
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let mut files = migrations(dir)?;
    if let Operation::Resolve { name, applied } = op {
        let message = resolve(&mut tx, &files, name, applied)?;
        tx.commit()?;
        return Ok(message);
    }
    let applied = verify(&mut tx, &files)?;
    if let Operation::Rollback { name, allow } = op {
        let last = applied
            .checked_sub(1)
            .ok_or("there is no applied migration to roll back")?;
        let file = &files[last];
        if file.name != name {
            return Err(format!(
                "rollback must name the latest applied migration ({})",
                file.name
            )
            .into());
        }
        let empty = Catalog::default();
        let previous = last
            .checked_sub(1)
            .map(|i| &files[i].target)
            .unwrap_or(&empty);
        let forward = plan::diff(previous, &file.target)?;
        if forward.sql() != file.sql || !forward.destructive.is_empty() {
            return Err("automatic rollback requires a generated forward migration that did not remove data or convert column types; restore manually, then use migrate resolve".into());
        }
        let inverse = plan::diff(&file.target, previous)?;
        inverse.require_consent(allow)?;
        tx.batch_execute(&inverse.sql())?;
        if catalog::read(&mut tx)? != *previous {
            return Err(
                "rollback did not reproduce the preceding catalog; changes rolled back".into(),
            );
        }
        tx.execute(
            "DELETE FROM _gondra_migrations WHERE name=$1 AND checksum=$2",
            &[&name, &file.checksum],
        )?;
        tx.commit()?;
        return Ok(format!(
            "Rolled back {name}; the forward migration is pending"
        ));
    }
    if matches!(op, Operation::Reset) {
        let current = catalog::read(&mut tx)?;
        tx.batch_execute(&plan::diff(&current, &Catalog::default())?.sql())?;
        tx.batch_execute("DROP TABLE IF EXISTS _gondra_migrations")?;
    }
    tx.commit()?;
    match op {
        Operation::Status => {
            if files.is_empty() {
                Ok("No migrations.".into())
            } else {
                Ok(files
                    .iter()
                    .enumerate()
                    .map(|(i, m)| {
                        format!(
                            "{} {}",
                            if i < applied { "applied" } else { "pending" },
                            m.name
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
        }
        Operation::Reset => {
            deploy(&mut client, &files, 0, true)?;
            Ok(format!(
                "Reset database and reapplied {} migration(s).",
                files.len()
            ))
        }
        Operation::Deploy { allow } => {
            deploy(&mut client, &files, applied, allow)?;
            Ok(format!(
                "Applied {} pending migration(s).",
                files.len() - applied
            ))
        }
        Operation::Dev { name, allow } => {
            deploy(&mut client, &files, applied, allow)?;
            let mut tx = begin(&mut client)?;
            let live = catalog::read(&mut tx)?;
            let target = catalog::desired(&mut tx, &ddl(schema)?)?;
            let changes = plan::diff(&live, &target)?;
            if changes.is_empty() {
                return Ok("Schema is up to date.".into());
            }
            changes.require_consent(allow)?;
            let path = write_migration(dir, files.len() + 1, name, &changes.sql(), &target)?;
            files = migrations(dir)?;
            let file = files.last().ok_or("new migration file missing")?;
            apply(&mut tx, file)?;
            tx.commit()?;
            Ok(format!("Created and applied {}", path.display()))
        }
        _ => unreachable!(),
    }
}

pub fn pull(env: &str) -> Result<String> {
    pull::render(env)
}
