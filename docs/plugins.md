# Declarative plugins

Gondra includes a signed, offline OpenAPI generator. Install it in a Gondra project and generate a document from the current schema.

```sh
gondra plugin add @gondra/generator-openapi --offline
gondra generate
gondra plugin list
```

The document is `gondra-plugin.gondra.generator-openapi.openapi.json` in the configured client output directory, usually `db/`. Its OpenAPI 3.1 components describe Gondra's logical model and field names, enum labels, scalar types, nullable fields, arrays, and relationships. It leaves `paths` empty for an application to define its own HTTP operations. These logical schema names are independent of Go's JSON field naming conventions.

```sh
gondra plugin remove @gondra/generator-openapi
gondra generate
```

Removal prunes dependencies that are no longer reachable. On the next generation Gondra removes previously generated plugin documents and preserves edited files. If an output has been edited or a handwritten file occupies the generated path, move that file before retrying.

## Versions and the lockfile

Names have the form `@scope/name`. Each segment starts with a lowercase ASCII letter and may contain lowercase letters, digits, and hyphens. Pass a bare version to select it exactly or a quoted SemVer range to allow compatible releases.

```sh
gondra plugin add '@example/public-api@1.2.3'
gondra plugin add '@example/public-api@^1.2'
```

Gondra resolves the combined dependency constraints, rejects dependency cycles, and checks each candidate's compatibility with the installed CLI version. It prefers the latest compatible release of the requested package and retains compatible locked versions of other packages where available. Commit `gondra.plugins.lock` to share the exact direct and transitive versions, artifact checksums, and package signatures. `plugin list` reads this file locally. When committing generated plugin documents, also commit their adjacent `.gondra-plugin-outputs.json` ownership record. Keep generated plugin files byte-identical across Git checkouts by adding `gondra-plugin.*.openapi.json -text` to an existing project’s `.gitattributes`. New projects include this rule. Ignore `.gondra/` and `**/.gondra-plugin-outputs.lock` in application repositories. The plugin store is separate from the Go module cache and leaves `go.mod` and `go.sum` to Go.

## Using an external registry

The default registry consists entirely of the embedded, signed snapshot. To use a different registry, pin its independently obtained Ed25519 public key in the project's `gondra.toml`.

```toml
[plugins]
registry = "https://packages.example.org/gondra"
public_key = "${GONDRA_PLUGIN_PUBLIC_KEY}"
cache = ".gondra/cache/plugins"
```

The public key is 32 bytes encoded as hex. A native absolute path or a directory relative to `gondra.toml` can replace the HTTPS URL for a local registry. The cache location is optional. Each configured registry is an independent catalog. Generate and other core commands work without configuring a registry in projects that use no plugins.

`plugin add` refreshes and verifies the index. With `--offline`, it uses the last verified index and previously cached packages. A fresh checkout containing a lockfile can run `generate` to fetch its exact missing objects; a populated cache allows generation without network access. Gondra checks the checksum and signature before consuming each package, including cached copies. The cache can be deleted and restored from the registry. Installed roots and transitive versions change together under a project lock.

## Publishing an index

An external registry can be a static HTTPS directory or a local fixture. Publish a package object before the index that references it. Registry clients read the following files.

| Path | Contents |
| --- | --- |
| `index.json` | UTF-8 JSON catalog using format 1 |
| `index.sig` | Hex Ed25519 signature of the exact `index.json` bytes |
| `packages/<sha256>.json` | Immutable package JSON named by its lowercase SHA-256 digest |

A release includes metadata, the package digest, and an Ed25519 signature over the exact package bytes. The following Python example publishes one release to an empty local directory using the `cryptography` library and an existing publisher-managed Ed25519 PEM key. Keep the signing key outside the registry. For a catalog with existing releases, preserve those entries when updating the index.

```python
import hashlib
import json
import os
from pathlib import Path
from cryptography.hazmat.primitives.serialization import (
    Encoding, PublicFormat, load_pem_private_key,
)

directory = Path("registry")
(directory / "packages").mkdir(parents=True, exist_ok=True)
key = load_pem_private_key(Path(os.environ["PUBLISHER_KEY_FILE"]).read_bytes(), password=None)
name, version = "@example/public-api", "1.2.3"
metadata = {
    "kind": "openapi-components",
    "gondra": ">=0.2.0, <1.0.0",
    "dependencies": {},
}
package = {
    "name": name,
    "version": version,
    "metadata": metadata,
    "title": "Public API models",
    "descriptions": {"User": "An application user", "User.email": "Contact address"},
}
data = (json.dumps(package, indent=2) + "\n").encode()
digest = hashlib.sha256(data).hexdigest()
(directory / "packages" / (digest + ".json")).write_bytes(data)
release = {"metadata": metadata, "sha256": digest, "signature": key.sign(data).hex()}
index = {"format": 1, "packages": {name: {version: release}}}
raw_index = (json.dumps(index, indent=2) + "\n").encode()
(directory / "index.json").write_bytes(raw_index)
(directory / "index.sig").write_text(key.sign(raw_index).hex() + "\n")
print(key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw).hex())
```

`openapi-components` is the approved plugin type. Its only package-specific settings are `title` and optional descriptions keyed by model, enum, or `Model.field`. Dependencies use the same type and can supply shared descriptions. Descriptions are merged in depth-first dependency order, with sibling dependencies sorted by name. The root package's own descriptions take precedence. Only directly installed plugins produce documents. The installer rejects unsupported kinds and unknown JSON properties. It never launches package-provided hooks or executables.
