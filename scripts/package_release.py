#!/usr/bin/env python3
"""Package the native release CLI for the version recorded in its Cargo manifest."""

import argparse
import json
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parents[1]


def output(*command):
    return subprocess.check_output(command, cwd=ROOT, text=True).strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--tag", help="published release tag, e.g. v0.2.0")
    mode.add_argument("--candidate", action="store_true", help="verify an archive for the current manifest version")
    parser.add_argument("--out", type=Path, default=ROOT / "target" / "dist")
    args = parser.parse_args()

    metadata = json.loads(output("cargo", "metadata", "--locked", "--format-version=1", "--no-deps"))
    package = next(pkg for pkg in metadata["packages"] if pkg["name"] == "gondra")
    version = package["version"]
    tag = f"v{version}" if args.candidate else args.tag
    if tag != f"v{version}":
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
    base = args.out / f"gondra-{tag}-{target}"
    # The updater consumes the verified standalone executable. Package managers
    # install the corresponding archive, which includes the license and README.
    shutil.copy2(binary, Path(f"{base}.exe") if windows else base)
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
    with tempfile.TemporaryDirectory(prefix="gondra release smoke ") as extracted:
        if windows:
            with zipfile.ZipFile(archive) as bundle:
                bundle.extractall(extracted)
        else:
            with tarfile.open(archive) as bundle:
                bundle.extractall(extracted, filter="data")
        installed = Path(extracted) / name
        source = ROOT / "examples" / "vision" / "schema.gondra"
        result = json.loads(output(str(installed), "--json", "validate", str(source)))
        if not result["ok"] or result["data"]["models"] != 4:
            sys.exit("packaged CLI could not validate the four-model example")
        project = Path(extracted) / "Project With Spaces"
        safe_env = os.environ.copy()
        for key in ("GONDRA_CONFIG", "GONDRA_ENV", "GONDRA_REGISTRY", "GONDRA_REGISTRY_KEY", "DATABASE_URL"):
            safe_env.pop(key, None)
        safe_env.update(GONDRA_NO_UPDATE_NOTICES="1", GOWORK="off", GOPROXY="off")
        cli = str(installed)
        def smoke(directory, *args):
            result = subprocess.check_output([cli, "--non-interactive", "--json", *args], cwd=directory, env=safe_env, text=True)
            if not json.loads(result)["ok"]:
                sys.exit(f"packaged CLI failed {args[0]}")
        smoke(extracted, "init", str(project), "--module", "example.com/release-smoke")
        for args in [("doctor",), ("validate",), ("plugin", "add", "@gondra/generator-openapi", "--offline"), ("generate",)]:
            smoke(project, *args)
        outputs = list(project.rglob("gondra-plugin.gondra.generator-openapi.openapi.json"))
        if len(outputs) != 1 or not json.loads(outputs[0].read_text(encoding="utf-8")).get("openapi"):
            sys.exit("packaged CLI did not generate its bundled OpenAPI output")
    print(archive)


if __name__ == "__main__":
    main()
