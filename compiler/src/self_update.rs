//! Official-release discovery, authenticated artifacts and native executable replacement.
use super::Result;
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const REPOSITORY: &str = "Drexal-Labs/gondra";
const ISSUER: &str = "https://token.actions.githubusercontent.com";
const MANIFEST: &str = "SHA256SUMS";
const SIGNATURE: &str = "SHA256SUMS.sigstore.json";
const BINARY_LIMIT: u64 = 128 * 1024 * 1024;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    id: u64,
}
impl Release {
    fn version(&self) -> Result<Version> {
        parse_version(&self.tag_name)
    }
    fn asset(&self, name: &str) -> Result<u64> {
        let mut found = self.assets.iter().filter(|a| a.name == name);
        let asset = found
            .next()
            .ok_or_else(|| format!("release {} is missing {name}", self.tag_name))?;
        if found.next().is_some() {
            return Err(format!("duplicate release asset {name}").into());
        }
        Ok(asset.id)
    }
    fn compatible(&self, target: &str) -> bool {
        [MANIFEST, SIGNATURE, &binary_name(&self.tag_name, target)]
            .iter()
            .all(|name| self.asset(name).is_ok())
    }
}
fn parse_version(value: &str) -> Result<Version> {
    Ok(Version::parse(value.strip_prefix('v').unwrap_or(value))
        .map_err(|_| "expected an exact semantic version such as 0.3.0 or v0.3.0-beta.1")?)
}
fn host() -> Result<&'static str> {
    match (env::consts::OS, env::consts::ARCH) {
        ("linux", "x86_64") if cfg!(target_env = "gnu") => Ok("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") if cfg!(target_env = "gnu") => Ok("aarch64-unknown-linux-gnu"),
        ("macos", "x86_64") => Ok("x86_64-apple-darwin"),
        ("macos", "aarch64") => Ok("aarch64-apple-darwin"),
        ("windows", "x86_64") if cfg!(target_env = "msvc") => Ok("x86_64-pc-windows-msvc"),
        ("windows", "aarch64") if cfg!(target_env = "msvc") => Ok("aarch64-pc-windows-msvc"),
        _ => Err(
            "this build target does not have an official release binary; use cargo install".into(),
        ),
    }
}
fn binary_name(tag: &str, target: &str) -> String {
    let ext = if target.contains("windows") {
        ".exe"
    } else {
        ""
    };
    format!("gondra-{tag}-{target}{ext}")
}

struct Github(ureq::Agent);
impl Github {
    fn new(timeout: Duration) -> Self {
        Self(
            ureq::Agent::config_builder()
                .https_only(true)
                .timeout_global(Some(timeout))
                .build()
                .into(),
        )
    }
    fn bytes(&self, path: &str, accept: &str, limit: u64) -> Result<Vec<u8>> {
        // Every initial request goes to the official GitHub API. ureq's default
        // redirect policy drops Authorization on redirects to release storage.
        let url = format!("https://api.github.com/repos/{REPOSITORY}/{path}");
        let mut req = self
            .0
            .get(&url)
            .header("Accept", accept)
            .header("User-Agent", "gondra-release-updater")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = env::var("GH_TOKEN")
            .or_else(|_| env::var("GITHUB_TOKEN"))
            .ok()
            .filter(|v| !v.is_empty())
        {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        let mut res=req.call().map_err(|e|match e {ureq::Error::StatusCode(code)=> format!("GitHub returned HTTP {code} for {path}; check the release or your repository read access"), _=>format!("could not connect to GitHub for {path}")})?;
        Ok(res.body_mut().with_config().limit(limit).read_to_vec()?)
    }
    fn release(&self, exact: Option<&str>, channel: &str, target: &str) -> Result<Release> {
        if !matches!(channel, "stable" | "beta") {
            return Err("expected --channel stable or beta".into());
        }
        if let Some(v) = exact {
            let tag = format!("v{}", parse_version(v)?);
            let release: Release = serde_json::from_slice(&self.bytes(
                &format!("releases/tags/{tag}"),
                "application/vnd.github+json",
                2 << 20,
            )?)?;
            if release.draft || release.tag_name != tag || !release.compatible(target) {
                return Err(
                    format!("{tag} has no published signed release binary for {target}").into(),
                );
            }
            return Ok(release);
        }
        let mut best = None;
        for page in 1.. {
            let entries: Vec<Release> = serde_json::from_slice(&self.bytes(
                &format!("releases?per_page=100&page={page}"),
                "application/vnd.github+json",
                16 << 20,
            )?)?;
            let more = entries.len() == 100;
            for r in entries {
                consider(&mut best, r, channel, target)
            }
            if !more {
                break;
            }
        }
        best.map(|(_, r)| r)
            .ok_or_else(|| format!("no signed {channel} release is available for {target}").into())
    }
    fn asset(&self, id: u64, limit: u64) -> Result<Vec<u8>> {
        self.bytes(
            &format!("releases/assets/{id}"),
            "application/octet-stream",
            limit,
        )
    }
}
fn consider(best: &mut Option<(Version, Release)>, release: Release, channel: &str, target: &str) {
    let Ok(v) = release.version() else { return };
    if release.tag_name != format!("v{v}")
        || release.draft
        || !release.compatible(target)
        || (channel == "stable" && (release.prerelease || !v.pre.is_empty()))
    {
        return;
    }
    if best.as_ref().is_none_or(|(prev, _)| v > *prev) {
        *best = Some((v, release));
    }
}
fn verify_signature(bytes: &[u8], bundle: &[u8], identity: &str, issuer: &str) -> Result<()> {
    use sigstore_verify::{trust_root::TrustedRoot, types::Bundle, VerificationPolicy, Verifier};
    let root = TrustedRoot::from_json(include_str!("self_update/trusted_root.json"))?;
    let signed: Bundle = serde_json::from_slice(bundle)?;
    Verifier::new(&root)?
        .verify(bytes, &signed, &VerificationPolicy::new(identity, issuer))
        .map_err(|e| format!("release signature verification failed: {e}"))?;
    Ok(())
}
fn checksum(manifest: &[u8], name: &str) -> Result<String> {
    let mut found = None;
    for line in std::str::from_utf8(manifest)?.lines() {
        let (hash, file) = line
            .split_once("  ")
            .ok_or("invalid release checksum manifest")?;
        if file == name {
            if found.is_some() || hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err("ambiguous or invalid checksum for the release binary".into());
            }
            found = Some(hash.to_ascii_lowercase());
        }
    }
    found.ok_or_else(|| format!("the signed manifest does not list {name}").into())
}
fn stage_and_check(
    bytes: &[u8],
    hash: &str,
    version: &Version,
    directory: &Path,
) -> Result<tempfile::TempPath> {
    if format!("{:x}", Sha256::digest(bytes)) != hash {
        return Err("release binary checksum mismatch".into());
    }
    let mut candidate = tempfile::Builder::new()
        .prefix("gondra-update-")
        .suffix(env::consts::EXE_SUFFIX)
        .tempfile_in(directory)?;
    candidate.write_all(bytes)?;
    candidate.as_file().sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        candidate
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    let path = candidate.into_temp_path();
    confirm(path.as_ref(), version)?;
    Ok(path)
}
fn confirm(path: &Path, version: &Version) -> Result<()> {
    let out = Command::new(path)
        .arg("--version")
        .env("GONDRA_NO_UPDATE_NOTICES", "1")
        .output()?;
    if !out.status.success()
        || std::str::from_utf8(&out.stdout)?.trim() != format!("gondra {version}")
    {
        return Err("the release executable did not report the expected version".into());
    }
    Ok(())
}
// self-replace handles the Windows running-image rename and the Unix atomic swap.
// Keep an independent recovery copy until the installed bytes and version match.
fn file_digest(path: &Path) -> Result<String> {
    let mut digest = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}
fn install_candidate(
    executable: &Path,
    candidate: &Path,
    expected: &str,
    desired: &Version,
    replace: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<()> {
    let directory = executable.parent().ok_or("missing executable directory")?;
    let backup = tempfile::Builder::new()
        .prefix(".gondra-previous-")
        .suffix(env::consts::EXE_SUFFIX)
        .tempfile_in(directory)?
        .into_temp_path();
    fs::copy(executable, &backup)?;
    let previous = file_digest(&backup)?;
    let installed = (|| -> Result<()> {
        replace(candidate)?;
        if file_digest(executable)? != expected {
            return Err("installed release checksum differs from the verified binary".into());
        }
        confirm(executable, desired)
    })();
    if let Err(cause) = installed {
        if file_digest(executable).ok().as_ref() != Some(&previous) {
            if let Err(failed) = backup.persist(executable) {
                let backup = failed.path.keep()?;
                return Err(format!(
                    "update failed ({cause}); restore the previous executable from {}",
                    backup.display()
                )
                .into());
            }
        }
        return Err(format!("update failed; preserved previous executable: {cause}").into());
    }
    Ok(())
}
pub fn run(version: Option<&str>, channel: &str, check: bool) -> Result<(String, Value)> {
    let installed = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let target = host()?;
    let api = Github::new(Duration::from_secs(60));
    let r = api.release(version, channel, target)?;
    let desired = r.version()?;
    let need = if version.is_some() {
        desired != installed
    } else {
        desired > installed
    };
    let mut info = json!({"installed":installed.to_string(),"available":desired.to_string(),"target":target,"channel":channel,"update_available":need,"updated":false});
    if check || !need {
        return Ok((
            format!(
                "Installed {installed}; {} available for {target}: {desired}",
                if version.is_some() {
                    "requested release"
                } else {
                    channel
                }
            ),
            info,
        ));
    }
    let executable = env::current_exe()?;
    // Hold a per-installation lock through replacement and version confirmation.
    // A second copy of the previous binary can already be in flight.
    let lock_path = executable.with_file_name(".gondra-update.lock");
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .map_err(|e| format!("cannot update the CLI installation directory: {e}"))?;
    lock.lock()?;
    if confirm(&executable, &desired).is_ok() {
        return Ok((format!("Gondra {desired} is already installed"), info));
    }
    confirm(&executable, &installed)
        .map_err(|_| "the installed CLI changed during the update; rerun the update command")?;
    let manifest = api.asset(r.asset(MANIFEST)?, 1 << 20)?;
    let signature = api.asset(r.asset(SIGNATURE)?, 1 << 20)?;
    let identity = format!(
        "https://github.com/{REPOSITORY}/.github/workflows/release.yml@refs/tags/{}",
        r.tag_name
    );
    verify_signature(&manifest, &signature, &identity, ISSUER)?;
    let name = binary_name(&r.tag_name, target);
    let hash = checksum(&manifest, &name)?;
    let bytes = api.asset(r.asset(&name)?, BINARY_LIMIT)?;
    let candidate = stage_and_check(
        &bytes,
        &hash,
        &desired,
        executable.parent().ok_or("missing executable directory")?,
    )?;
    install_candidate(&executable, &candidate, &hash, &desired, |path| {
        self_replace::self_replace(path)
    })?;
    info["updated"] = json!(true);
    info["installed"] = json!(desired.to_string());
    info["update_available"] = json!(false);
    Ok((format!("Updated Gondra {installed} to {desired}"), info))
}

#[derive(Serialize, Deserialize)]
struct Notice {
    checked: u64,
    version: Option<String>,
}
fn cache_path() -> Option<PathBuf> {
    env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            if cfg!(windows) {
                env::var_os("LOCALAPPDATA").map(PathBuf::from)
            } else {
                env::var_os("HOME").map(|p| {
                    PathBuf::from(p).join(if cfg!(target_os = "macos") {
                        "Library/Caches"
                    } else {
                        ".cache"
                    })
                })
            }
        })
        .map(|p| p.join("gondra").join("release-notice.json"))
}
/// Best-effort terminal notice. The CLI suppresses it for machine-readable and quiet output.
pub fn notice() {
    use std::io::IsTerminal;
    if !std::io::stderr().is_terminal()
        || env::var_os("CI").is_some()
        || env::var_os("GONDRA_NO_UPDATE_NOTICES").is_some()
    {
        return;
    }
    let (Some(path), Ok(target), Ok(installed)) = (
        cache_path(),
        host(),
        Version::parse(env!("CARGO_PKG_VERSION")),
    ) else {
        return;
    };
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return;
    };
    let now = now.as_secs();
    let cached = fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Notice>(&b).ok())
        .filter(|n| n.checked <= now && now - n.checked < 86400);
    let entry = cached.unwrap_or_else(|| {
        let api = Github::new(Duration::from_millis(750));
        let release = api
            .bytes("releases/latest", "application/vnd.github+json", 2 << 20)
            .ok()
            .and_then(|b| serde_json::from_slice::<Release>(&b).ok())
            .filter(|r| !r.draft && !r.prerelease && r.compatible(target));
        let entry = Notice {
            checked: now,
            version: release
                .and_then(|r| r.version().ok())
                .filter(|v| v.pre.is_empty())
                .map(|v| v.to_string()),
        };
        if let Some(dir) = path.parent() {
            if fs::create_dir_all(dir).is_ok() {
                if let Ok(mut f) = tempfile::NamedTempFile::new_in(dir) {
                    if serde_json::to_writer(f.as_file_mut(), &entry).is_ok() {
                        let _ = f.persist(&path);
                    }
                }
            }
        }
        entry
    });
    if let Some(v) = entry
        .version
        .and_then(|v| Version::parse(&v).ok())
        .filter(|v| v > &installed)
    {
        eprintln!("Gondra {v} is available. Run `gondra update --cli` to install it.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TARGET: &str = "x86_64-unknown-linux-gnu";
    fn release(tag: &str, pre: bool) -> Release {
        let names = [
            MANIFEST.to_owned(),
            SIGNATURE.to_owned(),
            binary_name(tag, TARGET),
        ];
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: pre,
            assets: names
                .into_iter()
                .enumerate()
                .map(|(i, name)| Asset {
                    name,
                    id: i as u64 + 1,
                })
                .collect(),
        }
    }
    #[test]
    fn choose_highest_compatible_semantic_version() {
        let mut best = None;
        consider(&mut best, release("v0.8.0", false), "stable", TARGET);
        consider(&mut best, release("v0.10.0", false), "stable", TARGET);
        consider(&mut best, release("v0.11.0-beta.1", true), "stable", TARGET);
        let mut unsigned = release("v1.0.0", false);
        unsigned.assets.retain(|a| a.name != SIGNATURE);
        consider(&mut best, unsigned, "stable", TARGET);
        let mut draft = release("v2.0.0", false);
        draft.draft = true;
        consider(&mut best, draft, "stable", TARGET);
        assert_eq!(best.as_ref().unwrap().0.to_string(), "0.10.0");
        consider(&mut best, release("v0.11.0-beta.1", true), "beta", TARGET);
        assert_eq!(best.unwrap().0.to_string(), "0.11.0-beta.1");
        assert!(parse_version("../../wrong").is_err());
        assert_eq!(
            binary_name("v1.0.0", "aarch64-pc-windows-msvc"),
            "gondra-v1.0.0-aarch64-pc-windows-msvc.exe"
        );
    }
    #[test]
    fn keyless_verification_checks_artifact_and_exact_publisher() {
        let content = include_bytes!("../tests/update-fixtures/cosign-v3-blob.txt");
        let bundle = include_bytes!("../tests/update-fixtures/cosign-v3-blob.sigstore.json");
        let id = "w.vollprecht@gmail.com";
        let issuer = "https://github.com/login/oauth";
        verify_signature(content, bundle, id, issuer).unwrap();
        assert!(verify_signature(b"changed", bundle, id, issuer).is_err());
        assert!(verify_signature(
            content,
            bundle,
            "https://github.com/Drexal-Labs/gondra/.github/workflows/release.yml@refs/tags/v1.0.0",
            ISSUER
        )
        .is_err());
        assert!(verify_signature(content, b"{}", id, issuer).is_err());
    }
    #[test]
    fn selected_asset_must_have_one_valid_signed_checksum() {
        let sum = "a".repeat(64);
        let line = format!("{sum}  gondra-bin\n");
        assert_eq!(checksum(line.as_bytes(), "gondra-bin").unwrap(), sum);
        assert!(checksum(line.repeat(2).as_bytes(), "gondra-bin").is_err());
        assert!(checksum(line.as_bytes(), "gondra-other").is_err());
        assert!(checksum(b"wrong  gondra-bin", "gondra-bin").is_err());
    }
    #[test]
    fn failed_platform_swap_restores_the_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("original");
        fs::write(&exe, b"known previous executable").unwrap();
        let result = install_candidate(
            &exe,
            &dir.path().join("candidate"),
            "unused",
            &Version::parse("1.2.3").unwrap(),
            |_| {
                fs::remove_file(&exe)?;
                Err(std::io::Error::other("simulated interrupted copy"))
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"known previous executable");
    }
    // Called only by the parent test with a private copy of this test executable.
    #[test]
    fn replacement_helper() {
        let Some(path) = env::var_os("GONDRA_TEST_UPDATE_PAYLOAD") else {
            return;
        };
        let bytes = fs::read(&path).unwrap();
        let directory = Path::new(&path).parent().unwrap();
        let version = Version::parse("9.8.7").unwrap();
        let exe = env::current_exe().unwrap();
        let candidate = stage_and_check(
            &bytes,
            &env::var("GONDRA_TEST_UPDATE_DIGEST").unwrap(),
            &version,
            directory,
        )
        .unwrap();
        install_candidate(
            &exe,
            &candidate,
            &env::var("GONDRA_TEST_UPDATE_DIGEST").unwrap(),
            &version,
            |path| self_replace::self_replace(path),
        )
        .unwrap();
    }
    #[test]
    fn replacement_preserves_previous_executable_on_failure_and_confirms_success() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(format!("old{}", env::consts::EXE_SUFFIX));
        let payload = dir
            .path()
            .join(format!("payload{}", env::consts::EXE_SUFFIX));
        let source = dir.path().join("version.rs");
        fs::write(&source, r#"fn main(){println!("gondra 9.8.7")}"#).unwrap();
        assert!(Command::new("rustc")
            .arg(&source)
            .arg("-o")
            .arg(&payload)
            .status()
            .unwrap()
            .success());
        fs::copy(env::current_exe().unwrap(), &exe).unwrap();
        let original = Sha256::digest(fs::read(&exe).unwrap());
        let spawn = |hash: &str| {
            Command::new(&exe)
                .args(["--exact", "self_update::tests::replacement_helper"])
                .env("GONDRA_TEST_UPDATE_PAYLOAD", &payload)
                .env("GONDRA_TEST_UPDATE_DIGEST", hash)
                .output()
                .unwrap()
        };
        assert!(!spawn(&"0".repeat(64)).status.success());
        assert_eq!(Sha256::digest(fs::read(&exe).unwrap()), original);
        let bytes = fs::read(&payload).unwrap();
        let digest = format!("{:x}", Sha256::digest(&bytes));
        assert!(stage_and_check(
            &bytes,
            &digest,
            &Version::parse("1.0.0").unwrap(),
            dir.path()
        )
        .is_err());
        let result = spawn(&digest);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert_eq!(fs::read(&exe).unwrap(), bytes);
    }
}
