#!/usr/bin/env python3
"""Prime Homebrew or Scoop's native cache from authenticated, signed release assets."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tempfile
from urllib.parse import urlsplit

REPO = "Drexal-Labs/gondra"
FORMULA = "drexal-labs/gondra/gondra"


def command(*args, env=None):
    return subprocess.check_output(args, text=True, env=env).strip()


def manifest_info(manager, scoop_root):
    if manager == "homebrew":
        env = dict(os.environ, HOMEBREW_NO_AUTO_UPDATE="1")
        tap = Path(command("brew", "--repository", "drexal-labs/gondra", env=env))
        manifest = tap / "Formula" / "gondra.rb"
        match = re.search(r'^  version "([0-9A-Za-z.+-]+)"$', manifest.read_text(), re.MULTILINE)
        if not match:
            raise SystemExit("Could not read the tapped Gondra formula version")
        return match.group(1), manifest, "gondra.rb"
    if os.name != "nt":
        raise SystemExit("Select scoop on the Windows host that owns the cache")
    manifest = scoop_root / "buckets" / "gondra" / "bucket" / "gondra.json"
    return json.loads(manifest.read_text(encoding="utf-8-sig"))["version"], manifest, "gondra.json"


def native_cache(manager, manifest, version, scoop_root):
    if manager == "homebrew":
        env = dict(os.environ, HOMEBREW_NO_AUTO_UPDATE="1")
        cache = Path(command("brew", "--cache", "--formula", "--build-from-source", FORMULA, env=env))
        return cache.name.split("--")[-1], cache
    data = json.loads(manifest.read_text(encoding="utf-8-sig"))
    arch = "arm64" if os.environ.get("PROCESSOR_ARCHITEW6432", platform.machine()).lower() in {"arm64", "aarch64"} else "64bit"
    url = data["architecture"][arch]["url"]
    # Ask the installed Scoop version to compute its native cache key. Paths
    # and the URL are passed as environment data, never PowerShell source.
    core = scoop_root / "apps" / "scoop" / "current" / "lib" / "core.ps1"
    env = dict(os.environ, GONDRA_SCOOP_CORE=str(core), GONDRA_VERSION=version, GONDRA_ARCHIVE_URL=url)
    code = "$ErrorActionPreference='Stop'; . $env:GONDRA_SCOOP_CORE; [Console]::Write((cache_path 'gondra' $env:GONDRA_VERSION $env:GONDRA_ARCHIVE_URL))"
    ps = shutil.which("pwsh") or "powershell.exe"
    cache = Path(command(ps, "-NoProfile", "-NonInteractive", "-Command", code, env=env))
    return Path(urlsplit(url).path).name, cache


def verify_digest(path, expected):
    with path.open("rb") as stream:
        actual = hashlib.file_digest(stream, "sha256").hexdigest()
    if actual != expected:
        raise ValueError(f"checksum mismatch for {path.name}")


def populate(manager, root):
    version, installed_manifest, manifest_name = manifest_info(manager, root)
    tag = "v" + version
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?", tag):
        raise ValueError("invalid package version in local feed")
    with tempfile.TemporaryDirectory(prefix="gondra private cache ") as work:
        stage = Path(work)
        flags = [part for name in [manifest_name, "SHA256SUMS", "SHA256SUMS.sigstore.json"] for part in ("--pattern", name)]
        subprocess.run(["gh", "release", "download", tag, "--repo", "github.com/" + REPO, "--dir", work, *flags], check=True)
        subprocess.run(["cosign", "verify-blob", "--bundle", str(stage / "SHA256SUMS.sigstore.json"), "--certificate-identity", f"https://github.com/{REPO}/.github/workflows/release.yml@refs/tags/{tag}", "--certificate-oidc-issuer", "https://token.actions.githubusercontent.com", str(stage / "SHA256SUMS")], check=True)
        sums = {}
        for line in (stage / "SHA256SUMS").read_text().splitlines():
            digest, name = line.split("  ", 1)
            if name in sums or not re.fullmatch(r"[0-9a-f]{64}", digest):
                raise ValueError("invalid signed checksum manifest")
            sums[name] = digest
        verify_digest(stage / manifest_name, sums[manifest_name])
        # Git checkouts can normalize native line endings, particularly on Windows.
        if installed_manifest.read_text(encoding="utf-8-sig") != (stage / manifest_name).read_text(encoding="utf-8"):
            raise ValueError("local package manifest differs from the signed release manifest")
        # Brew evaluates Ruby formulas to resolve cache paths. Consult it only
        # after matching the local formula to the signed package definition.
        archive, cache = native_cache(manager, installed_manifest, version, root)
        if not re.fullmatch(rf"gondra-{re.escape(tag)}-(?:aarch64|x86_64)-(?:apple-darwin|unknown-linux-gnu|pc-windows-msvc)\.(?:tar\.gz|zip)", archive):
            raise ValueError("unexpected archive name in local feed")
        subprocess.run(["gh", "release", "download", tag, "--repo", "github.com/" + REPO, "--dir", work, "--pattern", archive], check=True)
        verify_digest(stage / archive, sums[archive])
        cache.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=cache.parent, delete=False) as dest:
            temp = Path(dest.name)
        try:
            shutil.copyfile(stage / archive, temp)
            temp.replace(cache)
        finally:
            temp.unlink(missing_ok=True)
        print(f"Verified {archive} and populated {manager} cache at {cache}")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("manager", choices=("homebrew", "scoop"))
    cli.add_argument("--scoop-root", type=Path, default=Path(os.environ.get("SCOOP", Path.home() / "scoop")))
    args = cli.parse_args()
    populate(args.manager, args.scoop_root)
