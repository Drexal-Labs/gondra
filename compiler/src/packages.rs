//! Go owns dependency resolution, downloads and checksum verification.
use super::{atomic_write, Result};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::Path,
    process::Command,
};

#[derive(Subcommand)]
pub enum Package {
    /// Add a Go module, optionally at module@version
    Add { module: String },
    /// Remove a required Go module
    Remove { module: String },
    /// Download project dependencies; --tidy also reconciles imports with go.mod
    Install {
        #[arg(long)]
        tidy: bool,
    },
    /// List the resolved Go module graph
    List,
}

pub enum Operation {
    Package(Package),
    Update(Vec<String>),
}

pub fn module_dir(start: &Path) -> Result<&Path> {
    start
        .ancestors()
        .find(|p| p.join("go.mod").is_file())
        .ok_or_else(|| "no go.mod found; run gondra init or enter a Go module".into())
}

fn module_path(spec: &str, allow_version: bool) -> Result<&str> {
    let (path, version) = spec.split_once('@').unwrap_or((spec, ""));
    if path.is_empty()
        || path.starts_with(['-', '.', '/'])
        || path.ends_with('/')
        || path.contains("...")
        || path.contains("//")
        || matches!(path, "all" | "std" | "cmd" | "tool" | "go" | "toolchain")
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_~/".contains(&b))
        || spec.contains('@')
            && (!allow_version
                || version.is_empty()
                || version == "none"
                || !version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b)))
    {
        return Err("expected a single Go module path, optionally with an explicit version for add or update".into());
    }
    Ok(path)
}

fn run_go(
    dir: &Path,
    args: &[&str],
    flags: &[OsString],
    values: &[String],
) -> Result<(String, String)> {
    let out = Command::new("go")
        .current_dir(dir)
        .env("GOWORK", "off")
        .args(args)
        .args(flags)
        .args(values)
        .output()
        .map_err(|e| {
            format!(
                "starting go {}: {e}; install Go and check PATH",
                args.join(" ")
            )
        })?;
    let log = gondra::schema::redact_credentials(&String::from_utf8_lossy(&out.stderr));
    if !out.status.success() {
        return Err(format!(
            "go {} failed ({}): {}",
            args.join(" "),
            out.status,
            log.trim()
        )
        .into());
    }
    Ok((String::from_utf8(out.stdout)?, log))
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
struct Requirement {
    path: String,
    version: String,
    #[serde(default)]
    indirect: bool,
}

fn requirements(dir: &Path, file: &Path) -> Result<BTreeMap<String, Requirement>> {
    #[derive(Deserialize)]
    struct GoMod {
        #[serde(rename = "Require")]
        require: Option<Vec<Requirement>>,
    }
    let (out, _) = run_go(
        dir,
        &["mod", "edit", "-json"],
        &[file.as_os_str().into()],
        &[],
    )?;
    let parsed: GoMod = serde_json::from_str(&out)?;
    Ok(parsed
        .require
        .unwrap_or_default()
        .into_iter()
        .map(|r| (r.path.clone(), r))
        .collect())
}

fn checksum_file(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn list(dir: &Path) -> Result<(String, Value)> {
    // Read the graph with the caller's go.work overrides and Go's normal readonly mode.
    let result = Command::new("go")
        .current_dir(dir)
        .args(["list", "-m", "-json", "-mod=readonly", "all"])
        .output()
        .map_err(|e| format!("starting go list: {e}; install Go and check PATH"))?;
    if !result.status.success() {
        return Err(format!(
            "go list failed: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        )
        .into());
    }
    let out = result.stdout;
    let mut lines = vec![];
    let mut modules = vec![];
    for entry in serde_json::Deserializer::from_slice(&out).into_iter::<Value>() {
        let entry = entry?;
        let path = entry["Path"]
            .as_str()
            .ok_or("go list returned a module without a path")?;
        let version = entry["Version"].as_str().unwrap_or("");
        let mut line = format!("{path} {version}").trim_end().to_owned();
        if let Some(replacement) = entry["Replace"]["Path"].as_str() {
            line.push_str(&format!(
                " => {replacement} {}",
                entry["Replace"]["Version"].as_str().unwrap_or("")
            ));
        }
        lines.push(line.trim_end().to_owned());
        modules.push(
            json!({"path":path,"version":entry["Version"],"main":entry["Main"]==true,
            "indirect":entry["Indirect"]==true,"replacement":entry["Replace"]["Path"]}),
        );
    }
    Ok((lines.join("\n"), json!({"modules":modules})))
}

pub fn execute(start: &Path, operation: Operation) -> Result<(String, Value)> {
    if matches!(operation, Operation::Package(Package::List)) {
        return list(start);
    }
    let dir = module_dir(start)?.canonicalize()?;
    // Multiple Gondra processes may operate on the same module. Go commands use an
    // alternate modfile until all steps succeed. Relative replace directives still
    // resolve against the original module root.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".gondra.lock"))?;
    lock.lock()?;
    let stage = tempfile::tempdir()?;
    let modfile = dir.join("go.mod");
    let sumfile = dir.join("go.sum");
    let original = fs::read_to_string(&modfile)?;
    let old_sum = checksum_file(&sumfile)?;
    let staged = stage.path().join("go.mod");
    let staged_sum = stage.path().join("go.sum");
    fs::write(&staged, &original)?;
    if let Some(sum) = &old_sum {
        fs::write(&staged_sum, sum)?;
    }
    let mut flag = OsString::from("-modfile=");
    flag.push(&staged);
    let before = requirements(&dir, &staged)?;
    let mut logs = vec![];
    let mut go = |args: &[&str], values: &[String]| -> Result<()> {
        let (out, log) = run_go(&dir, args, std::slice::from_ref(&flag), values)?;
        for s in [out, log] {
            if !s.trim().is_empty() {
                logs.push(s.trim().to_owned());
            }
        }
        Ok(())
    };
    let action = match operation {
        Operation::Package(Package::Add { module }) => {
            module_path(&module, true)?;
            go(&["get"], &[module])?;
            "Added Go dependency"
        }
        Operation::Package(Package::Remove { module }) => {
            module_path(&module, false)?;
            if !before.contains_key(&module) {
                return Err(format!("{module} is not required in go.mod").into());
            }
            go(&["get"], &[format!("{module}@none")])?;
            "Removed Go dependency"
        }
        Operation::Package(Package::Install { tidy }) => {
            if tidy {
                go(&["mod", "tidy"], &[])?;
            }
            go(&["mod", "download"], &["all".into()])?;
            "Installed Go dependencies"
        }
        Operation::Update(mut modules) => {
            if modules.is_empty() {
                modules = before
                    .values()
                    .filter(|r| !r.indirect)
                    .map(|r| r.path.clone())
                    .collect();
            }
            for spec in &mut modules {
                let path = module_path(spec, true)?;
                if !before.contains_key(path) {
                    return Err(format!("{path} is not required in go.mod; use gondra add").into());
                }
                if !spec.contains('@') {
                    spec.push_str("@latest");
                }
            }
            if !modules.is_empty() {
                go(&["get"], &modules)?;
            }
            "Updated Go dependencies"
        }
        Operation::Package(Package::List) => unreachable!(),
    };
    let after = requirements(&dir, &staged)?;
    let new_mod = fs::read_to_string(staged)?;
    let new_sum = checksum_file(&staged_sum)?;
    if fs::read_to_string(&modfile)? != original || checksum_file(&sumfile)? != old_sum {
        return Err(
            "go.mod or go.sum changed during dependency resolution; retry the command".into(),
        );
    }
    // Commit a superset of checksums first so interruption can never leave the
    // active go.mod with a sum that belongs only to the other module graph.
    if new_sum != old_sum && new_mod != original {
        let sums: BTreeSet<_> = old_sum
            .iter()
            .chain(&new_sum)
            .flat_map(|s| s.lines())
            .collect();
        if !sums.is_empty() {
            let union = sums.into_iter().collect::<Vec<_>>().join("\n") + "\n";
            atomic_write(&sumfile, &union)?;
        }
    }
    if new_mod != original {
        atomic_write(&modfile, &new_mod)?;
    }
    if new_sum != old_sum {
        match new_sum {
            Some(s) => atomic_write(&sumfile, &s)?,
            None if sumfile.exists() => fs::remove_file(&sumfile)?,
            None => {}
        }
    }
    let mut changes = vec![];
    let mut text = vec![action.to_owned()];
    for name in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        let old = before.get(name);
        let new = after.get(name);
        if old != new {
            let describe = |r: Option<&Requirement>| {
                r.map(|r| {
                    format!(
                        "{}{}",
                        r.version,
                        if r.indirect { " (indirect)" } else { "" }
                    )
                })
                .unwrap_or_else(|| "absent".into())
            };
            text.push(format!("{name}  {} -> {}", describe(old), describe(new)));
            changes.push(json!({"path":name,"before":old,"after":new}));
        }
    }
    text.extend(logs.iter().cloned());
    Ok((text.join("\n"), json!({"changes":changes,"go_output":logs})))
}
