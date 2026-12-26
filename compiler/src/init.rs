use super::{
    config::{self, Config},
    parent, Result, EXAMPLE,
};
use gondra::{generator, schema};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn checked(output: io::Result<Output>, operation: &str) -> Result<Output> {
    let result=output.map_err(|e|if e.kind()==io::ErrorKind::NotFound {format!("{operation}: install Go 1.25 or later and make its go executable available on PATH")}else{format!("{operation}: {e}")})?;
    if !result.status.success() {
        return Err(format!(
            "{operation}: {}",
            schema::redact_credentials(String::from_utf8_lossy(&result.stderr).trim())
        )
        .into());
    }
    Ok(result)
}
fn go_mod(dir: &Path) -> Result<Option<(PathBuf, String)>> {
    for ancestor in dir.ancestors() {
        if ancestor.join("go.mod").is_file() {
            let result = checked(
                Command::new("go")
                    .args(["mod", "edit", "-json"])
                    .env("GOWORK", "off")
                    .current_dir(ancestor)
                    .output(),
                "reading Go module",
            )?;
            let parsed: serde_json::Value = serde_json::from_slice(&result.stdout)?;
            let name = parsed["Module"]["Path"]
                .as_str()
                .ok_or("go.mod is missing its module path")?;
            return Ok(Some((ancestor.to_owned(), name.to_owned())));
        }
    }
    Ok(None)
}
fn suggested_name(root: &Path) -> String {
    let name = root.file_name().and_then(|s| s.to_str()).unwrap_or("app");
    let slug = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>();
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "app".into()
    } else {
        slug.to_owned()
    }
}
fn prompt_module(default: &str) -> Result<String> {
    eprint!("Go module path [{default}]: ");
    io::stderr().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Err("project initialization cancelled before choosing a Go module".into());
    }
    let name = line.trim();
    Ok(if name.is_empty() {
        default.into()
    } else {
        name.into()
    })
}

/// Track only this invocation's creations. Existing project files are never
/// replaced, and an error removes new files before trying their directories.
#[derive(Default)]
struct Created {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}
impl Created {
    fn directory(&mut self, path: &Path) -> io::Result<()> {
        if path.is_dir() {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            self.directory(parent)?;
        }
        match fs::create_dir(path) {
            Ok(()) => self.dirs.push(path.to_owned()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => (),
            Err(e) => return Err(e),
        };
        Ok(())
    }
    fn write(&mut self, path: &Path, data: &[u8]) -> Result<()> {
        self.directory(parent(path))?;
        let mut file =
            fs::File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.files.push(path.to_owned());
        file.write_all(data)?;
        Ok(())
    }
    fn add(&mut self, path: &Path, data: &[u8]) -> Result<()> {
        if path.exists() {
            if !path.is_file() {
                return Err(format!("{} exists and is not a regular file", path.display()).into());
            }
        } else {
            self.write(path, data)?;
        }
        Ok(())
    }
    fn undo(&self) {
        for file in self.files.iter().rev() {
            let _ = fs::remove_file(file);
        }
        for dir in self.dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
}
fn relative(root: &Path, file: &Path) -> String {
    for (up, ancestor) in root.ancestors().enumerate() {
        if let Ok(tail) = file.strip_prefix(ancestor) {
            let mut rel = PathBuf::new();
            for _ in 0..up {
                rel.push("..");
            }
            rel.push(tail);
            let text = rel
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            return if text.is_empty() { ".".into() } else { text };
        }
    }
    file.to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}
fn string(s: &str) -> String {
    toml::Value::String(s.to_owned()).to_string()
}

pub fn project(
    root: &Path,
    schema_override: Option<&Path>,
    config_file: &Path,
    config: &Config,
    module: Option<&str>,
    interactive: bool,
    named_project: bool,
) -> Result<Vec<PathBuf>> {
    let root = std::env::current_dir()?.join(root);
    let mut created = Created::default();
    let result = (|| -> Result<()> {
        created.directory(&root)?;
        let root = fs::canonicalize(&root)?;
        // Serializes initialization including across aliases for the same project directory.
        use sha2::{Digest, Sha256};
        let key = Sha256::digest(root.as_os_str().as_encoded_bytes());
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(std::env::temp_dir().join(format!("gondra-init-{key:x}.lock")))?;
        lock.lock()?;
        let file = std::env::current_dir()?.join(config_file);
        let existing_config = file.is_file();
        let explicit_schema = schema_override.is_some() || config.paths.schema.is_some();
        let schema_path = schema_override
            .map(|p| std::env::current_dir().map(|dir| dir.join(p)))
            .transpose()?
            .or(config.path(config.paths.schema.as_deref())?)
            .unwrap_or_else(|| {
                if root.join("schema.gondra").is_file() || existing_config {
                    root.join("schema.gondra")
                } else {
                    root.join("schema/schema.gondra")
                }
            });
        let existing_schema = match fs::read_to_string(&schema_path) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let source = existing_schema.as_deref().unwrap_or(EXAMPLE);
        let parsed =
            schema::parse(source).map_err(|e| format!("{}: {e}", schema_path.display()))?;
        generator::check_names(&parsed)?;
        let schema_dir = parent(&schema_path);
        let output = config
            .path(config.paths.client.as_deref())?
            .unwrap_or_else(|| match parsed.generator_output.as_deref() {
                Some(custom) => schema_dir.join(custom),
                None if existing_config || explicit_schema => schema_dir.join("db"),
                None => root.join("db"),
            });
        let migrations = config
            .path(config.paths.migrations.as_deref())?
            .unwrap_or_else(|| {
                if existing_config || explicit_schema {
                    schema_dir.join("migrations")
                } else {
                    root.join("migrations")
                }
            });
        let seed = config
            .seed
            .package
            .as_deref()
            .map(config::expand)
            .transpose()?;
        let seed_dir = if let Some(path) = seed
            .as_deref()
            .filter(|p| p.starts_with("./") || p.starts_with(".\\"))
        {
            config.base.join(path)
        } else if existing_config {
            schema_dir.join("seed")
        } else {
            root.join("seed")
        };
        let example = root.join("cmd/example/main.go");
        if existing_config
            && existing_schema.is_some()
            && output.join("client.go").is_file()
            && output.join("schema.sql").is_file()
            && migrations.is_dir()
            && example.is_file()
        {
            return Err(
                "project is already initialized; use gondra generate to refresh its client".into(),
            );
        }
        let current = go_mod(&root)?;
        let requested = module.map(str::to_owned).or(config
            .project
            .module
            .as_deref()
            .map(config::expand)
            .transpose()?);
        let local_module = root.join("go.mod").is_file();
        let create_module = current.is_none()
            || (!local_module
                && (named_project
                    || requested
                        .as_ref()
                        .is_some_and(|n| current.as_ref().is_some_and(|m| m.1 != *n))));
        let stage = tempfile::tempdir()?;
        let (module_root, module_name) = if create_module {
            let default = requested.clone().unwrap_or_else(|| suggested_name(&root));
            let name = if interactive && module.is_none() {
                prompt_module(&default)?
            } else {
                default
            };
            if name.is_empty()
                || name.starts_with('-')
                || name.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(
                    "--module must be a Go module path, for example example.com/myapp".into(),
                );
            }
            checked(
                Command::new("go")
                    .args(["mod", "init", &name])
                    .env("GOWORK", "off")
                    .current_dir(stage.path())
                    .output(),
                "initializing Go module",
            )?;
            checked(
                Command::new("go")
                    .args([
                        "mod",
                        "edit",
                        "-go=1.25.0",
                        &format!(
                            "-require=github.com/Drexal-Labs/gondra@v{}",
                            env!("CARGO_PKG_VERSION")
                        ),
                    ])
                    .env("GOWORK", "off")
                    .current_dir(stage.path())
                    .output(),
                "pinning Gondra runtime dependency",
            )?;
            (root.clone(), name)
        } else {
            let m = current.expect("found Go module");
            if requested.as_ref().is_some_and(|name| name != &m.1) {
                return Err("--module disagrees with the existing go.mod".into());
            }
            m
        };
        // Canonicalize an existing ancestor when a configured client path does not exist yet.
        created.directory(&output)?;
        let absolute_output = fs::canonicalize(&output)?;
        let relative_output = absolute_output.strip_prefix(&module_root).map_err(|_| {
            "generated client must be inside the Go module to scaffold a runnable example"
        })?;
        let import = if relative_output.as_os_str().is_empty() {
            module_name.clone()
        } else {
            format!(
                "{}/{}",
                module_name,
                relative_output
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/")
            )
        };
        if import
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '`' | '\\'))
        {
            return Err("the client import path is invalid; use a Go package directory without spaces or specify --module for a nested Go project".into());
        }
        let generated = stage.path().join("generated");
        super::generate(&parsed, &generated, &config.gofmt()?)?;
        for filename in ["client.go", "schema.sql"] {
            let dest = absolute_output.join(filename);
            let content = fs::read(generated.join(filename))?;
            if dest.exists() {
                if fs::read(&dest)? != content {
                    return Err(format!("preserving {}; choose an empty client directory or run gondra generate explicitly",dest.display()).into());
                }
            } else {
                created.write(&dest, &content)?;
            }
        }
        if create_module {
            created.write(
                &root.join("go.mod"),
                &fs::read(stage.path().join("go.mod"))?,
            )?;
        }
        if existing_schema.is_none() {
            created.write(&schema_path, source.as_bytes())?;
        }
        created.directory(&migrations)?;
        created.add(
            &migrations.join(".gitattributes"),
            b"migration.sql -text\nschema.json -text\n",
        )?;
        created.add(
            &root.join(".gitattributes"),
            b"gondra-plugin.*.openapi.json -text\n",
        )?;
        if seed.is_none()
            || seed
                .as_deref()
                .is_some_and(|s| s.starts_with("./") || s.starts_with(".\\"))
        {
            created.directory(&seed_dir)?;
        }
        let starter = schema::parse(EXAMPLE).expect("built-in schema");
        if parsed.models.iter().any(|m| m == &starter.models[0])
            && (seed.is_none()
                || seed
                    .as_deref()
                    .is_some_and(|s| s.starts_with("./") || s.starts_with(".\\")))
        {
            let src =
                include_str!("../templates/seed.go.tmpl").replace("__GONDRA_IMPORT__", &import);
            created.add(&seed_dir.join("main.go"), src.as_bytes())?;
        }
        let src = include_str!("../templates/example.go.tmpl")
            .replace("__GONDRA_IMPORT__", &serde_json::to_string(&import)?);
        created.add(&example, src.as_bytes())?;
        if !existing_config {
            created.directory(parent(&file))?;
            let config_dir = fs::canonicalize(parent(&file))?;
            let name = config
                .project
                .name
                .clone()
                .unwrap_or_else(|| suggested_name(&root));
            let schema_path = relative(&config_dir, &fs::canonicalize(&schema_path)?);
            let client = relative(&config_dir, &absolute_output);
            let migration_path = relative(&config_dir, &fs::canonicalize(&migrations)?);
            let mut settings = format!(
                r#"[project]
name = {name}
module = {module}

[paths]
schema = {schema}
client = {client}
migrations = {migrations}

[database]
provider = "postgresql"
url = "${{DATABASE_URL}}"
"#,
                name = string(&name),
                module = string(&module_name),
                schema = string(&schema_path),
                client = string(&client),
                migrations = string(&migration_path)
            );
            if seed_dir.join("main.go").is_file() {
                let seed_path = relative(&config_dir, &fs::canonicalize(&seed_dir)?);
                let package = if Path::new(&seed_path).is_absolute() || seed_path.starts_with("../")
                {
                    seed_path
                } else {
                    format!("./{seed_path}")
                };
                settings.push_str(&format!("\n[seed]\npackage = {}\n", string(&package)));
            }
            created.write(&file, settings.as_bytes())?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        created.undo();
        return Err(e);
    }
    Ok(created.files)
}
