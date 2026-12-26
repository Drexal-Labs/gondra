use super::{config::Config, generate_client, packages, read_schema, Result};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

pub fn doctor(config: &Config, path: &Path, database: bool) -> Result<(String, Value)> {
    let mut checks = vec![];
    let mut failed = false;
    let mut record = |name: &str, result: Result<String>| {
        let ok = result.is_ok();
        failed |= !ok;
        let detail = result.unwrap_or_else(|e| e.to_string());
        checks.push(json!({"name":name,"ok":ok,"detail":detail}));
    };
    record(
        "Go toolchain",
        (|| {
            let go = Command::new("go")
                .args(["env", "GOVERSION"])
                .output()
                .map_err(|e| format!("install Go 1.25 or newer and check PATH: {e}"))?;
            let version = String::from_utf8(go.stdout)?.trim().to_owned();
            if !go.status.success() {
                return Err("go env GOVERSION failed".into());
            }
            let numbers = version
                .strip_prefix("go")
                .unwrap_or("")
                .split('.')
                .take(2)
                .map(|s| {
                    s.trim_end_matches(|c: char| !c.is_ascii_digit())
                        .parse::<u32>()
                        .unwrap_or(0)
                })
                .collect::<Vec<_>>();
            if numbers.as_slice() < [1, 25].as_slice() {
                return Err(format!("Go 1.25 or newer is required (found {version})").into());
            }
            Ok(version)
        })(),
    );
    record(
        "Go formatter",
        (|| {
            let formatter = config.gofmt()?;
            let status = Command::new(&formatter)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("install gofmt or set compiler.gofmt: {e}"))?;
            if !status.status.success() {
                return Err("gofmt failed to format empty input".into());
            }
            Ok(formatter.display().to_string())
        })(),
    );
    record(
        "Go module",
        packages::module_dir(&config.base).map(|p| p.join("go.mod").display().to_string()),
    );
    record(
        "Schema",
        read_schema(path).map(|s| format!("{} models in {}", s.models.len(), path.display())),
    );
    if database {
        record(
            "PostgreSQL",
            (|| {
                let key = read_schema(path)?.datasource_env;
                config.db_env(&key)?;
                gondra::migration::connect_unlocked(&key)?.simple_query("SELECT 1")?;
                Ok("connected".to_owned())
            })(),
        );
    }
    let message = checks
        .iter()
        .map(|c| {
            format!(
                "{} {}: {}",
                if c["ok"] == true { "OK" } else { "FAIL" },
                c["name"].as_str().unwrap_or_default(),
                c["detail"].as_str().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    if failed {
        return Err(message.into());
    }
    Ok((message, json!({"checks":checks})))
}

pub fn dev(
    config: &Config,
    path: &Path,
    watch: bool,
    json_output: bool,
    quiet: bool,
) -> Result<(String, Value)> {
    let build = || -> Result<(String, Value)> {
        let schema = read_schema(path)?;
        let out = generate_client(config, path, &schema, None)?;
        Ok((
            format!(
                "Validated {} models and generated {}",
                schema.models.len(),
                out.display()
            ),
            json!({"models":schema.models.len(),"output":out}),
        ))
    };
    if !watch {
        return build();
    }
    if !quiet && !json_output {
        eprintln!("Watching {}", path.display());
    }
    let mut previous = None;
    loop {
        // Byte comparison also catches atomic editor saves with unchanged mtimes.
        let contents = match fs::read(path) {
            Ok(bytes) => Ok(bytes),
            Err(e) => Err(e.kind()),
        };
        if previous.as_ref() != Some(&contents) {
            match build() {
                Ok((message, data)) if json_output => {
                    println!("{}", json!({"ok":true,"message":message,"data":data}))
                }
                Ok((message, _)) if !quiet => println!("{message}"),
                Ok(_) => {}
                Err(error) => {
                    let message = gondra::schema::redact_credentials(&error.to_string());
                    if json_output {
                        println!("{}", json!({"ok":false,"error":message}));
                    } else {
                        eprintln!("gondra: {message}");
                    }
                }
            }
            previous = Some(contents);
            io::Write::flush(&mut io::stdout())?;
        }
        thread::sleep(Duration::from_millis(300));
    }
}
