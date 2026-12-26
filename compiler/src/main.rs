mod config;
mod format;
mod init;
mod studio;

use clap::{Parser, Subcommand, ValueEnum};
use gondra::{generator, migration, postgres, schema};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    error::Error,
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Read, Seek, Write},
    path::{Path, PathBuf},
    process::Command,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const EXAMPLE: &str = include_str!("../templates/schema.gondra");
const RUNTIME: &str = "github.com/Drexal-Labs/gondra/runtime";

#[derive(Parser)]
#[command(
    name = "gondra",
    version,
    about = "Schema-first PostgreSQL clients for Go"
)]
struct Cli {
    /// Path to the Gondra schema
    #[arg(long, global = true)]
    schema: Option<PathBuf>,
    /// Path to gondra.toml
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Select a named configuration environment
    #[arg(long, global = true, value_name = "NAME")]
    env: Option<String>,
    /// Write a machine-readable result
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Print the installed CLI version
    Version,
    /// Format a schema or check its formatting
    Format {
        #[arg(value_name = "SCHEMA", conflicts_with = "schema")]
        input: Option<PathBuf>,
        #[arg(long)]
        check: bool,
    },
    /// Start the authenticated local database browser
    Studio {
        /// Loopback port (zero selects an available port)
        #[arg(long, default_value_t = 5555)]
        port: u16,
        /// Enable confirmed record editing and deletion
        #[arg(long)]
        write: bool,
    },
    /// Manage SQL migrations and their PostgreSQL history
    Migrate {
        #[arg(long, global = true)]
        migrations: Option<PathBuf>,
        #[command(subcommand)]
        action: Migrate,
    },
    /// Inspect or synchronize a development schema
    Db {
        #[command(subcommand)]
        action: Database,
    },
    /// Create a starter schema
    Init,
    /// Parse and type-check the schema
    Validate {
        #[arg(value_name = "SCHEMA", conflicts_with = "schema")]
        input: Option<PathBuf>,
    },
    /// Generate the Go client and SQL schema
    Generate {
        #[arg(value_name = "SCHEMA", conflicts_with = "schema")]
        input: Option<PathBuf>,
        /// Output directory (defaults to db/ next to the schema)
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum Migrate {
    /// Generate and apply the next migration
    Dev {
        #[arg(long, default_value = "change")]
        name: String,
        #[arg(long)]
        allow_destructive: bool,
    },
    /// Apply pending, checksum-verified migrations
    Deploy {
        #[arg(long)]
        allow_destructive: bool,
    },
    /// Show applied and pending migrations and check drift
    Status,
    /// Print SQL from the live database to the schema file
    Diff {
        #[arg(long, value_enum, default_value_t=Source::Database)]
        from: Source,
        #[arg(long, value_enum, default_value_t=Source::Schema)]
        to: Source,
    },
    /// Show the recorded deployment history and application timestamps
    History,
    /// Mark a verified migration applied or rolled back
    Resolve {
        #[arg(
            long,
            required_unless_present = "rolled_back",
            conflicts_with = "rolled_back"
        )]
        applied: Option<String>,
        #[arg(long, required_unless_present = "applied")]
        rolled_back: Option<String>,
    },
    /// Reverse the latest applied migration after verifying its catalog and SQL
    Rollback {
        name: String,
        #[arg(long)]
        allow_destructive: bool,
    },
    /// Remove tracked schema objects and replay the recorded history
    Reset {
        #[arg(long)]
        force: bool,
        /// Run the configured Go seed after replay
        #[arg(long)]
        seed: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Source {
    Database,
    Schema,
    History,
}
impl From<Source> for migration::DiffSource {
    fn from(v: Source) -> Self {
        match v {
            Source::Database => Self::Database,
            Source::Schema => Self::Schema,
            Source::History => Self::History,
        }
    }
}

#[derive(Subcommand)]
enum Database {
    /// Run the configured Go seed program
    Seed,
    /// Apply the schema directly to a development database
    Push {
        #[arg(long)]
        preview: bool,
        #[arg(long)]
        allow_destructive: bool,
    },
    /// Print the current database as a Gondra schema
    Pull {
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn read_schema(path: &Path) -> Result<schema::Schema> {
    let source = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let parsed = schema::parse(&source).map_err(|e| format!("{}: {e}", path.display()))?;
    generator::check_names(&parsed).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(parsed)
}

fn generate(schema: &schema::Schema, out: &Path) -> Result<()> {
    let go = generator::generate(schema, RUNTIME)?;
    let sql = postgres::ddl(schema)?;
    fs::create_dir_all(out)?;
    let mut lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(out.join(".gondra.lock"))?;
    lock.lock()?;
    // The lock file also caches the last successful gofmt output. Verify the actual
    // outputs before skipping work so deleting or editing a generated file is detected.
    let fingerprint = format!("{:x}", Sha256::digest(go.as_bytes()));
    let mut previous = String::new();
    (&mut lock).take(132).read_to_string(&mut previous)?;
    if let Some((input, output)) = previous.split_once(' ') {
        if input == fingerprint
            && fs::read(out.join("schema.sql")).ok().as_deref() == Some(sql.as_bytes())
            && fs::read(out.join("client.go"))
                .is_ok_and(|contents| format!("{:x}", Sha256::digest(contents)) == output)
        {
            return Ok(());
        }
    }
    let stage = tempfile::tempdir_in(out)?;
    let go_path = stage.path().join("client.go");
    fs::write(&go_path, go)?;
    let formatted = Command::new("gofmt")
        .arg("-w")
        .arg(&go_path)
        .output()
        .map_err(|e| format!("running gofmt: {e}"))?;
    if !formatted.status.success() {
        return Err(format!(
            "formatting generated Go: {}",
            String::from_utf8_lossy(&formatted.stderr)
        )
        .into());
    }
    let go_hash = format!("{:x}", Sha256::digest(fs::read(&go_path)?));
    let mut save_cache = || -> std::io::Result<()> {
        lock.rewind()?;
        lock.set_len(0)?;
        write!(lock, "{fingerprint} {go_hash}")
    };
    fs::write(stage.path().join("schema.sql"), sql)?;
    for name in ["client.go", "schema.sql"] {
        let dest = out.join(name);
        if dest.exists() {
            let original = fs::read_to_string(&dest)?;
            let expected_header = if name == "client.go" {
                "// Code generated by Gondra."
            } else {
                "-- Generated by Gondra."
            };
            if !original.starts_with(expected_header) {
                return Err(format!(
                    "{} already exists and is not generated by Gondra",
                    dest.display()
                )
                .into());
            }
            if name == "client.go" {
                fs::copy(&dest, stage.path().join("client.go.previous"))?;
            }
        }
    }
    if ["client.go", "schema.sql"].iter().all(|name| {
        fs::read(out.join(name))
            .ok()
            .zip(fs::read(stage.path().join(name)).ok())
            .is_some_and(|(a, b)| a == b)
    }) {
        let _ = save_cache();
        return Ok(());
    }
    fs::rename(go_path, out.join("client.go"))?;
    if let Err(e) = fs::rename(stage.path().join("schema.sql"), out.join("schema.sql")) {
        let backup = stage.path().join("client.go.previous");
        if backup.exists() {
            fs::rename(backup, out.join("client.go"))?;
        } else {
            fs::remove_file(out.join("client.go"))?;
        }
        return Err(e.into());
    }
    let _ = save_cache();
    Ok(())
}

fn atomic_write(path: &Path, data: &str) -> Result<()> {
    fs::create_dir_all(parent(path))?;
    let mut stage = tempfile::NamedTempFile::new_in(parent(path))?;
    if let Ok(meta) = fs::metadata(path) {
        stage.as_file().set_permissions(meta.permissions())?;
    }
    stage.write_all(data.as_bytes())?;
    stage.persist(path)?;
    Ok(())
}

fn run(cli: Cli) -> Result<(String, Value)> {
    if matches!(cli.command, Action::Version) {
        return Ok((
            format!("gondra {}", env!("CARGO_PKG_VERSION")),
            json!({"version":env!("CARGO_PKG_VERSION")}),
        ));
    }
    let config = config::load(
        cli.config.as_deref(),
        cli.env.as_deref(),
        matches!(cli.command, Action::Init),
    )?;
    let positional = match &cli.command {
        Action::Generate { input, .. }
        | Action::Validate { input }
        | Action::Format { input, .. } => input.clone(),
        _ => None,
    };
    let path = positional
        .or(cli.schema)
        .or(config.path(config.paths.schema.as_deref())?)
        .unwrap_or_else(|| config.base.join("schema.gondra"));
    let environment = || -> Result<String> {
        let key = if path.exists() {
            read_schema(&path)?.datasource_env
        } else {
            "DATABASE_URL".into()
        };
        config.db_env(&key)?;
        Ok(key)
    };
    match cli.command {
        Action::Migrate { migrations, action } => {
            use migration::Operation::*;
            let schema = read_schema(&path)?;
            config.db_env(&schema.datasource_env)?;
            let dir = migrations
                .or(config.path(config.paths.migrations.as_deref())?)
                .unwrap_or_else(|| parent(&path).join("migrations"));
            if !cli.json && io::stderr().is_terminal() {
                eprintln!("Checking PostgreSQL migration state…");
            }
            if let Migrate::Diff { from, to } = action {
                let sql = migration::diff(&schema, &dir, from.into(), to.into())?;
                return Ok((sql.clone(), json!({"sql":sql})));
            }
            let op = match &action {
                Migrate::Dev {
                    name,
                    allow_destructive,
                } => Dev {
                    name,
                    allow: *allow_destructive,
                },
                Migrate::Deploy { allow_destructive } => Deploy {
                    allow: *allow_destructive,
                },
                Migrate::Rollback {
                    name,
                    allow_destructive,
                } => Rollback {
                    name,
                    allow: *allow_destructive,
                },
                Migrate::Status => Status,
                Migrate::History => History,
                Migrate::Resolve {
                    applied: Some(name),
                    ..
                } => Resolve {
                    name,
                    applied: true,
                },
                Migrate::Resolve {
                    rolled_back: Some(name),
                    ..
                } => Resolve {
                    name,
                    applied: false,
                },
                Migrate::Reset { force, .. } => {
                    if !*force {
                        if cli.json || !io::stdin().is_terminal() {
                            return Err(
                                "reset deletes data; pass --force to reset the managed database"
                                    .into(),
                            );
                        }
                        eprint!(
                            "Reset deletes data in the managed database. Type reset to continue: "
                        );
                        io::stderr().flush()?;
                        let mut reply = String::new();
                        io::stdin().read_line(&mut reply)?;
                        if reply.trim() != "reset" {
                            return Err("reset cancelled".into());
                        }
                    }
                    Reset
                }
                _ => unreachable!(),
            };
            let mut message = migration::run(&schema, &dir, op)?;
            if matches!(action, Migrate::Reset { seed: true, .. }) {
                config.seed(&schema.datasource_env, parent(&path))?;
                message.push_str("\nSeed completed.");
            }
            Ok((message, json!({"directory":dir})))
        }
        Action::Db {
            action:
                Database::Push {
                    preview,
                    allow_destructive,
                },
        } => {
            let schema = read_schema(&path)?;
            config.db_env(&schema.datasource_env)?;
            let sql = migration::run(
                &schema,
                parent(&path),
                migration::Operation::Push {
                    allow: allow_destructive,
                    preview,
                },
            )?;
            Ok((sql.clone(), json!({"preview":preview,"sql":sql})))
        }
        Action::Db {
            action: Database::Pull { out },
        } => {
            let source = migration::pull(&environment()?)?;
            if let Some(out) = out {
                atomic_write(&out, &source)?;
                Ok((format!("Wrote {}", out.display()), json!({"path":out})))
            } else {
                Ok((source.clone(), json!({"source":source})))
            }
        }
        Action::Db {
            action: Database::Seed,
        } => {
            config.seed(&environment()?, parent(&path))?;
            Ok(("Seed completed.".into(), json!({})))
        }
        Action::Init => {
            let file = cli
                .config
                .or_else(|| std::env::var_os("GONDRA_CONFIG").map(PathBuf::from))
                .unwrap_or_else(|| parent(&path).join("gondra.toml"));
            let created = init::project(&path, &file, &config)?;
            Ok((
                format!(
                    "Created {}",
                    created
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                json!({"files":created}),
            ))
        }
        Action::Format { check, .. } => {
            let original = fs::read_to_string(&path)?;
            let formatted = format::format(&original)?;
            let changed = original != formatted;
            if check && changed {
                return Err(format!("{} needs formatting", path.display()).into());
            }
            if changed {
                atomic_write(&path, &formatted)?;
            }
            Ok((
                format!(
                    "{} {}",
                    if check { "Checked" } else { "Formatted" },
                    path.display()
                ),
                json!({"schema":path,"changed":changed}),
            ))
        }
        Action::Validate { .. } => {
            let s = read_schema(&path)?;
            Ok((
                format!("Validated {} model(s)", s.models.len()),
                json!({"schema":path,"models":s.models.len(),"foreign_key_cycles":s.foreign_key_cycles()}),
            ))
        }
        Action::Generate { out, .. } => {
            let s = read_schema(&path)?;
            let out = out
                .or(config.path(config.paths.client.as_deref())?)
                .unwrap_or_else(|| {
                    parent(&path).join(s.generator_output.as_deref().unwrap_or("db"))
                });
            generate(&s, &out)?;
            Ok((
                format!("Generated {}", out.display()),
                json!({"output":out}),
            ))
        }
        Action::Studio { port, write } => {
            studio::serve(&environment()?, port, write, cli.json)?;
            Ok(("Studio stopped.".into(), json!({})))
        }
        Action::Version => unreachable!(),
    }
}
fn main() {
    let requested_json = std::env::args_os().any(|a| a == "--json");
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) if requested_json && err.use_stderr() => {
            println!("{}", json!({"ok":false,"error":err.to_string()}));
            std::process::exit(2);
        }
        Err(err) => err.exit(),
    };
    let is_json = cli.json;
    match run(cli) {
        Ok((message, data)) if is_json => {
            println!("{}", json!({"ok":true,"message":message,"data":data}))
        }
        Ok((message, _)) => println!("{}", message.trim_end_matches('\n')),
        Err(error) => {
            let message = error
                .downcast_ref::<::postgres::Error>()
                .map(migration::db_error)
                .unwrap_or_else(|| error.to_string());
            if is_json {
                println!("{}", json!({"ok":false,"error":message}));
            } else {
                eprintln!("gondra: {message}");
            }
            std::process::exit(1);
        }
    }
}
