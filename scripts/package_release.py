#!/usr/bin/env python3
"""Package the native release CLI for the version recorded in its Cargo manifest."""

import argparse
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import zipfile


ROOT = Path(__file__).resolve().parents[1]


def output(*command):
    return subprocess.check_output(command, cwd=ROOT, text=True).strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True, help="published release tag, e.g. v0.2.0")
    parser.add_argument("--out", type=Path, default=ROOT / "target" / "dist")
    args = parser.parse_args()

    metadata = json.loads(output("cargo", "metadata", "--locked", "--format-version=1", "--no-deps"))
    package = next(pkg for pkg in metadata["packages"] if pkg["name"] == "gondra")
    version = package["version"]
    if args.tag != f"v{version}":
        parser.error(f"release tag must match the CLI manifest version v{version}")

    rust_info = output("rustc", "-vV").splitlines()
    target = next(line.removeprefix("host: ") for line in rust_info if line.startswith("host: "))
    subprocess.run(["cargo", "build", "--locked", "--release", "--bin", "gondra", "--target", target], cwd=ROOT, check=True)
    windows = "windows" in target
    name = "gondra.exe" if windows else "gondra"
    binary = Path(metadata["target_directory"]) / target / "release" / name
    if output(str(binary), "--version") != f"gondra {version}":
        sys.exit("compiled executable does not report the manifest version")

    args.out.mkdir(parents=True, exist_ok=True)
    base = args.out / f"gondra-{args.tag}-{target}"
    files = [binary, ROOT / "LICENSE", ROOT / "README.md"]
    if windows:
        archive = Path(f"{base}.zip")
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as bundle:
            for path in files:
                bundle.write(path, path.name)
    else:
        archive = Path(f"{base}.tar.gz")
        with tarfile.open(archive, "w:gz") as bundle:
            for path in files:
                info = bundle.gettarinfo(str(path), path.name)
                info.mode = 0o755 if path == binary else 0o644
                info.uid = info.gid = 0
                info.uname = info.gname = ""
                with path.open("rb") as payload:
                    bundle.addfile(info, payload)
    print(archive)


if __name__ == "__main__":
    main()
