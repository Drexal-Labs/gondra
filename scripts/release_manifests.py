#!/usr/bin/env python3
"""Create package-manager manifests and the signed release's checksum input."""
import argparse
import hashlib
import json
from pathlib import Path
import re

REPO = "Drexal-Labs/gondra"
TARGETS = {
    "darwin_arm": "aarch64-apple-darwin", "darwin_x64": "x86_64-apple-darwin",
    "linux_arm": "aarch64-unknown-linux-gnu", "linux_x64": "x86_64-unknown-linux-gnu",
    "windows_arm": "aarch64-pc-windows-msvc", "windows_x64": "x86_64-pc-windows-msvc",
}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def manifests(tag, directory):
    if not re.fullmatch(r"v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", tag):
        raise ValueError("expected a release tag like v0.3.0")
    hashes, archives = {}, {}
    for key, target in TARGETS.items():
        base = f"gondra-{tag}-{target}"
        windows = key.startswith("windows")
        raw, archive = base + (".exe" if windows else ""), base + (".zip" if windows else ".tar.gz")
        for name in (raw, archive):
            hashes[name] = digest(directory / name)
        archives[key] = archive
    url = f"https://github.com/{REPO}/releases/download/{tag}"
    def resource(target):
        name = archives[target]
        return f'url "{url}/{name}"\n      sha256 "{hashes[name]}"'

    formula = f'''class Gondra < Formula
  desc "Schema-first PostgreSQL toolkit for Go"
  homepage "https://github.com/{REPO}"
  version "{tag[1:]}"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      {resource('darwin_arm')}
    else
      {resource('darwin_x64')}
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      {resource('linux_arm')}
    else
      {resource('linux_x64')}
    end
  end

  def install
    bin.install "gondra"
  end

  test do
    assert_equal "gondra #{{version}}", shell_output("#{{bin}}/gondra --version").strip
  end
end
'''
    (directory / "gondra.rb").write_text(formula, encoding="utf-8")
    scoop = {"version":tag[1:], "description":"Schema-first PostgreSQL toolkit for Go", "homepage":f"https://github.com/{REPO}", "license":"MIT", "architecture":{}, "bin":"gondra.exe"}
    for arch, key in [("64bit", "windows_x64"), ("arm64", "windows_arm")]:
        name = archives[key]
        scoop["architecture"][arch] = {"url":f"{url}/{name}", "hash":hashes[name]}
    (directory / "gondra.json").write_text(json.dumps(scoop,indent=2)+"\n",encoding="utf-8")
    for name in ("gondra.rb","gondra.json"):
        hashes[name] = digest(directory / name)
    (directory / "SHA256SUMS").write_text("".join(f"{value}  {name}\n" for name,value in sorted(hashes.items())), encoding="ascii")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--dist", required=True, type=Path)
    args = parser.parse_args()
    manifests(args.tag, args.dist)
