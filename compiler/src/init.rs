use super::{config::Config, parent, Result, EXAMPLE};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

fn go_module(dir: &Path) -> Result<Option<(PathBuf, String)>> {
    for ancestor in dir.ancestors() {
        let path = ancestor.join("go.mod");
        if !path.is_file() {
            continue;
        }
        let source = fs::read_to_string(path)?;
        let name = source
            .lines()
            .filter_map(|l| l.trim().strip_prefix("module "))
            .next()
            .and_then(|s| s.split_whitespace().next())
            .ok_or("invalid Go module declaration")?
            .trim_matches('"');
        return Ok(Some((ancestor.to_owned(), name.into())));
    }
    Ok(None)
}
fn create(path: &Path, source: &str, created: &mut Vec<PathBuf>, required: bool) -> Result<()> {
    fs::create_dir_all(parent(path))?;
    let mut out = match fs::File::create_new(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && !required => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", path.display()).into()),
    };
    created.push(path.to_owned());
    out.write_all(source.as_bytes())?;
    Ok(())
}
pub fn project(schema: &Path, file: &Path, config: &Config) -> Result<Vec<PathBuf>> {
    let mut created = Vec::new();
    let result = (|| -> Result<()> {
        create(schema, EXAMPLE, &mut created, true)?;
        let absolute_schema = fs::canonicalize(schema)?;
        fs::create_dir_all(parent(file))?;
        let config_dir = fs::canonicalize(parent(file))?;
        let stored_schema = absolute_schema
            .strip_prefix(&config_dir)
            .unwrap_or(&absolute_schema);
        let mut settings = format!(
            "[paths]\nschema = {}\n",
            toml::Value::String(stored_schema.to_string_lossy().into_owned())
        );
        let base = parent(&absolute_schema);
        let output = config
            .path(config.paths.client.as_deref())?
            .unwrap_or_else(|| base.join("db"));
        let seed_dir = if file.exists() {
            base.join("seed")
        } else {
            config_dir.join("seed")
        };
        if let Some((root, module)) = go_module(base)? {
            if let Ok(relative) = output.strip_prefix(&root) {
                if seed_dir.starts_with(&root) && config.seed.package.is_none() {
                    let path = relative
                        .iter()
                        .map(|part| part.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/");
                    let import = format!("{module}/{path}");
                    let source = include_str!("../templates/seed.go.tmpl")
                        .replace("__GONDRA_IMPORT__", &import);
                    create(&seed_dir.join("main.go"), &source, &mut created, false)?;
                    settings.push_str("\n[seed]\npackage = \"./seed\"\n");
                }
            }
        }
        create(file, &settings, &mut created, false)?;
        Ok(())
    })();
    if let Err(e) = result {
        for p in created.iter().rev() {
            let _ = fs::remove_file(p);
        }
        return Err(e);
    }
    Ok(created)
}
