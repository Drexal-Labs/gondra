from concurrent.futures import ThreadPoolExecutor
import hashlib
import subprocess
import json
from pathlib import Path
import tempfile
import unittest

from release_manifests import TARGETS, manifests
from publish_stable_feed import publish


class ManifestTests(unittest.TestCase):
    def test_all_signed_assets_match_the_native_architectures(self):
        with tempfile.TemporaryDirectory(prefix="gondra manifests ") as root:
            directory = Path(root)
            for target in TARGETS.values():
                base = f"gondra-v2.1.0-{target}"
                suffixes = (".exe", ".zip") if "windows" in target else ("", ".tar.gz")
                for suffix in suffixes:
                    (directory / (base + suffix)).write_bytes((target + suffix).encode())
            manifests("v2.1.0", directory)
            checks = {name: value for value, name in (line.split("  ") for line in (directory / "SHA256SUMS").read_text().splitlines())}
            self.assertEqual(len(checks), 14)
            for name, expected in checks.items():
                self.assertEqual(hashlib.sha256((directory / name).read_bytes()).hexdigest(), expected)
            formula = (directory / "gondra.rb").read_text()
            for _, target in TARGETS.items():
                if "windows" not in target:
                    self.assertIn(checks[f"gondra-v2.1.0-{target}.tar.gz"], formula)
            scoop = json.loads((directory / "gondra.json").read_text())
            for arch in ("64bit", "arm64"):
                package = scoop["architecture"][arch]
                self.assertEqual(checks[package["url"].split("/")[-1]], package["hash"])
            (directory / "gondra-v2.1.0-aarch64-apple-darwin").unlink()
            with self.assertRaises(FileNotFoundError):
                manifests("v2.1.0", directory)

    def test_concurrent_stable_releases_cannot_replace_a_newer_version(self):
        with tempfile.TemporaryDirectory() as root:
            directory = Path(root)
            origin = directory / "origin.git"
            subprocess.run(["git", "init", "--bare", "--quiet", str(origin)], check=True)
            def push_feed(version):
                clone = directory / version
                subprocess.run(["git", "clone", "--quiet", str(origin), str(clone)], check=True, capture_output=True)
                assets = clone / "assets"
                assets.mkdir()
                (assets / "gondra.rb").write_text(f"version {version}")
                (assets / "gondra.json").write_text(json.dumps({"version": version}))
                publish(clone, assets, "v" + version)
            with ThreadPoolExecutor(max_workers=3) as workers:
                list(workers.map(push_feed, ["2.1.0", "1.10.0", "2.0.0"]))
            push_feed("1.9.0")
            tip = subprocess.check_output(["git", "-C", str(origin), "show", "distribution:bucket/gondra.json"])
            self.assertEqual(json.loads(tip)["version"], "2.1.0")


if __name__ == "__main__":
    unittest.main()
