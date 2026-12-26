#!/usr/bin/env python3
"""Advance the dedicated distribution ref with a fast-forward-only Git update."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

REF = "refs/heads/distribution"


def publish(repo, assets, tag):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        return
    candidate = json.loads((assets / "gondra.json").read_bytes())["version"]
    if candidate != tag[1:]:
        raise ValueError("release tag and package version differ")
    def version(value):
        return tuple(int(n) for n in value.split("."))

    with tempfile.TemporaryDirectory() as work:
        env = dict(os.environ, GIT_INDEX_FILE=str(Path(work) / "index"))
        def git(*args, **kw):
            return subprocess.run(["git", *args], cwd=repo, env=env, capture_output=True, **kw)
        def read(*args, **kw):
            return git(*args, check=True, **kw).stdout.decode().strip()
        def remote_tip():
            result = git("ls-remote", "--exit-code", "--heads", "origin", REF)
            if result.returncode == 2:
                return None
            result.check_returncode()
            return result.stdout.decode().split()[0]

        for attempt in range(10):
            base = remote_tip()
            if base:
                read("fetch", "--depth=1", "origin", REF)
                base = read("rev-parse", "FETCH_HEAD")
                old = json.loads(read("show", f"{base}:bucket/gondra.json"))["version"]
                if version(old) > version(candidate):
                    print(f"Stable distribution already contains {old}")
                    return
                read("read-tree", base)
            else:
                read("read-tree", "--empty")
            for source, dest in [("gondra.rb", "Formula/gondra.rb"), ("gondra.json", "bucket/gondra.json")]:
                oid = read("hash-object", "-w", "--stdin", input=(assets / source).read_bytes())
                read("update-index", "--add", "--cacheinfo", f"100644,{oid},{dest}")
            tree = read("write-tree")
            if base and tree == read("rev-parse", f"{base}^{{tree}}"):
                return
            parent = ["-p", base] if base else []
            commit = read("-c", "user.name=github-actions[bot]", "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com", "commit-tree", tree, *parent, "-m", f"Distribute Gondra {tag}")
            result = git("push", "origin", f"{commit}:{REF}")
            if result.returncode == 0:
                return
            # A concurrent higher version may have won between fetch and push.
            # Retry only a changed ref. Permissions and transport errors fail the job.
            if remote_tip() == base:
                result.check_returncode()
        raise RuntimeError("stable distribution changed repeatedly; rerun the release job")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--repo", type=Path, required=True)
    cli.add_argument("--assets", type=Path, required=True)
    cli.add_argument("--tag", required=True)
    args = cli.parse_args()
    publish(args.repo, args.assets, args.tag)
