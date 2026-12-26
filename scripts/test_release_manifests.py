import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from release_manifests import TARGETS, manifests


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


if __name__ == "__main__":
    unittest.main()
