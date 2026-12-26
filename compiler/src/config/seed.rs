use super::Result;
use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command, Stdio},
};

const OUTPUT_LIMIT: usize = 65536;

// Read both pipes concurrently so either channel may be chatty. Quiet mode
// retains a bounded diagnostic tail to display if the seed fails.
fn forward(pipe: impl Read, secrets: &[&str], quiet: bool) -> io::Result<VecDeque<Vec<u8>>> {
    let mut reader = BufReader::new(pipe);
    let mut tail = VecDeque::new();
    let mut retained = 0;
    let mut line = Vec::new();
    let mut oversized = false;
    loop {
        let buffer = reader.fill_buf()?;
        let eof = buffer.is_empty();
        let take = buffer
            .iter()
            .position(|&b| b == b'\n')
            .map_or(buffer.len(), |n| n + 1);
        let complete = eof || (take > 0 && buffer[take - 1] == b'\n');
        if !oversized {
            if line.len() + take <= OUTPUT_LIMIT {
                line.extend_from_slice(&buffer[..take]);
            } else {
                line.clear();
                oversized = true;
            }
        }
        reader.consume(take);
        if complete && (!line.is_empty() || oversized) {
            let mut text = if oversized {
                "[seed output line exceeded 64 KiB]\n".to_owned()
            } else {
                String::from_utf8_lossy(&line).into_owned()
            };
            for &secret in secrets {
                text = text.replace(secret, "[REDACTED]");
            }
            let safe = gondra::schema::redact_credentials(&text).into_bytes();
            if quiet {
                retained += safe.len();
                tail.push_back(safe);
                while retained > OUTPUT_LIMIT {
                    retained -= tail.pop_front().expect("nonempty diagnostic tail").len();
                }
            } else {
                io::stderr().lock().write_all(&safe)?;
            }
            line.clear();
            oversized = false;
        }
        if eof {
            break;
        }
    }
    Ok(tail)
}

pub(super) fn run(dir: &Path, package: &str, url: &str, quiet: bool) -> Result<()> {
    let password = url.parse::<postgres::Config>().ok().and_then(|c| {
        c.get_password()
            .map(|p| String::from_utf8_lossy(p).into_owned())
    });
    let secrets = [Some(url), password.as_deref()]
        .into_iter()
        .flatten()
        .flat_map(str::lines)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let mut child = Command::new("go")
        .current_dir(dir)
        .args(["run", package])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("starting Go seed: {e}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let (status, out_tail, err_tail) = std::thread::scope(|scope| -> io::Result<_> {
        let a = scope.spawn(|| forward(stdout, &secrets, quiet));
        let b = scope.spawn(|| forward(stderr, &secrets, quiet));
        let status = child.wait()?;
        let out = a
            .join()
            .map_err(|_| io::Error::other("reading seed stdout"))??;
        let err = b
            .join()
            .map_err(|_| io::Error::other("reading seed stderr"))??;
        Ok((status, out, err))
    })?;
    if !status.success() {
        let mut output = io::stderr().lock();
        for line in out_tail.into_iter().chain(err_tail) {
            output.write_all(&line)?;
        }
        return Err(format!("Go seed failed ({status})").into());
    }
    Ok(())
}
