# Deploying Gondra with PostgreSQL

## Install matched versions

Use the same release for the compiler that generates application code, the migration CLI in the deployment job, and the Go runtime linked into the application. Run the following commands in the application module after generating the client. They use `v0.2.0` as an example release tag. They work once that tag and its release assets are available.

```sh
tag=v0.2.0
go get "github.com/Drexal-Labs/gondra/runtime@$tag"
go mod tidy
```

Official releases provide standalone CLI binaries and archives for 64-bit Intel/AMD and ARM on Linux, macOS and Windows. Linux builds target glibc on Ubuntu 24.04 and use system OpenSSL. Go applications require the Go runtime dependency shown above. Developers working with the prebuilt CLI do not need a Rust toolchain.

### Linux installer and manual verification

From a trusted tagged source checkout, run `sh scripts/install.sh --version "$tag"`. It installs into `~/.local/bin`, verifies the signed checksum list with Sigstore cosign 3, checks the binary digest and version, then replaces the destination. `--dir` selects another directory. Without a version it selects GitHub's latest published stable release. It uses an authenticated GitHub CLI for private repository downloads and curl for public releases. The public latest-release lookup also uses Python 3.

To install manually, download your archive, `SHA256SUMS` and `SHA256SUMS.sigstore.json` from the same official release. On Linux:

```sh
cosign verify-blob --bundle SHA256SUMS.sigstore.json \
  --certificate-identity "https://github.com/Drexal-Labs/gondra/.github/workflows/release.yml@refs/tags/$tag" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS
tar -xzf "gondra-$tag-x86_64-unknown-linux-gnu.tar.gz"
./gondra --version
```

On macOS, compare `shasum -a 256 <archive>` with the signed list. On Windows, compare `Get-FileHash -Algorithm SHA256 <archive>`, extract the ZIP, and run `gondra.exe --version`. Install the verified executable on `PATH`. To build from source on another platform:

```sh
cargo install --locked --git https://github.com/Drexal-Labs/gondra.git --tag "$tag" gondra
```

### Homebrew and Scoop

Each release contains a version-pinned `gondra.rb` Homebrew formula and `gondra.json` Scoop manifest. The `distribution` branch tracks the newest published stable package definitions under `Formula/` and `bucket/`. It first appears after the first signed stable release. A Homebrew installation can register this branch as a local tap:

```sh
tap="$(brew --repository)/Library/Taps/drexal-labs/homebrew-gondra"
mkdir -p "$(dirname "$tap")"
git clone --single-branch --branch distribution https://github.com/Drexal-Labs/gondra.git "$tap"
```

If Homebrew reports an untrusted tap, run `brew trust --formula drexal-labs/gondra/gondra` once for the formula from this checkout. For a private repository, prime the package cache as described below before installation. Install with `brew install drexal-labs/gondra/gondra`. Update the tap with `git -C "$tap" pull --ff-only`, refresh the private cache if needed, then run `brew upgrade drexal-labs/gondra/gondra`.

With Scoop, add the same stable branch to the local buckets directory:

```powershell
$scoopRoot = if ($env:SCOOP) { $env:SCOOP } else { "$HOME\scoop" }
$bucket = Join-Path $scoopRoot 'buckets\gondra'
git clone --single-branch --branch distribution https://github.com/Drexal-Labs/gondra.git $bucket
```

For a private repository, prime the Scoop cache before running `scoop install gondra/gondra`.

For a pinned version, the release's `gondra.rb` can be copied into a local Homebrew tap's `Formula` directory. Scoop accepts `scoop install .\gondra.json`. Verify their digests against the signed list. The manifests download archives from GitHub using URLs accessible to the package manager. For private repositories, authenticate the GitHub CLI (`gh auth login` or a scoped `GH_TOKEN`) and clone the tap/bucket using Git's credential helper. Before `brew install` or `scoop install`, run the matching command from a trusted Gondra source checkout:

```sh
python3 scripts/cache_private_package.py homebrew
```

```powershell
python scripts/cache_private_package.py scoop
```

The helper uses GitHub CLI authentication to prefetch the archive and release manifest, verifies the workflow's Sigstore signature using cosign 3, compares the signed manifest with the checked-out formula or bucket definition, and populates the archive at the package manager's own cache path. The regular install/upgrade command then consumes the cached, checksum-pinned archive. Pull the feed and repeat the cache command before each upgrade. `--scoop-root` selects a custom Scoop installation. Credentials are confined to the GitHub client and stay out of formulas, manifests and archive URLs.

### CLI self-updates

```sh
gondra update --cli --check
gondra update --cli
gondra update --cli --channel beta
gondra update --cli --to v0.3.0-beta.1
```

`--check` reads release metadata without downloading or replacing an executable. Stable chooses the highest compatible, completed non-prerelease. Beta also considers prereleases. An exact semantic version may intentionally downgrade the CLI. Without `--to`, updates only advance. Set `GH_TOKEN` or `GITHUB_TOKEN` with read access for a private repository. The updater contacts the canonical GitHub API over HTTPS and verifies the checksum list's Sigstore bundle against the GitHub Actions issuer and the exact repository workflow and tag. It verifies the binary digest and version before replacing the running executable and checks the installed version again. Use the package manager's upgrade command to keep its installation ledger in sync.

Interactive commands can display a cached stable-version notice. The latest-release lookup has a short timeout and is attempted at most once per day. Set `GONDRA_NO_UPDATE_NOTICES=1` to disable it. CI, quiet and JSON output suppress notices. Project dependency updates use `gondra update` without `--cli`.

For a private repository, authenticate Git using your organization's credential helper or CI checkout identity. Include `github.com/Drexal-Labs/*` in `GOPRIVATE` for direct module downloads. For an internal Go proxy, configure `GOPROXY` to its HTTPS URL, set `GONOPROXY=none` and include `github.com/Drexal-Labs/*` in `GONOSUMDB`. Store registry credentials in the CI secret manager. A private proxy can then serve the tag without sending its module path to the public checksum service.

## Separate database roles

Use a dedicated PostgreSQL database or managed schema for the application. Provision two login roles through your database administrator or managed service. Give `gondra_migrator` ownership of the application's schema. Give `gondra_app` only the privileges required to run the deployed application. The following example targets an existing database called `appdb`; the administrator supplies the roles' authentication separately.

```sql
CREATE ROLE gondra_migrator LOGIN;
CREATE ROLE gondra_app LOGIN;
GRANT CONNECT ON DATABASE appdb TO gondra_migrator, gondra_app;
CREATE SCHEMA app AUTHORIZATION gondra_migrator;
REVOKE ALL ON SCHEMA app FROM PUBLIC;
GRANT USAGE ON SCHEMA app TO gondra_app;
ALTER ROLE gondra_migrator IN DATABASE appdb SET search_path = app;
ALTER ROLE gondra_app IN DATABASE appdb SET search_path = app;
```

On a dedicated database, the administrator can revoke database-wide `CONNECT`, `TEMPORARY` and `CREATE` privileges from `PUBLIC` and grant back the necessary privileges per role. Inspect existing users before changing shared database defaults. Schema previews (`migrate diff`, `migrate dev`, and `db push`) build a temporary scratch schema inside a transaction and require database `CREATE`. Run those steps with a suitably privileged role in staging. The production deploy job applies reviewed migration files to the owned schema.

After deploying the blog example, the schema owner can grant application privileges on its tables:

```sql
GRANT SELECT, INSERT, UPDATE, DELETE ON app."user", app.post TO gondra_app;
```

Grant additional application tables individually as they are introduced. `GRANT USAGE` on a sequence is needed for app-created rows that draw from that sequence. Keep `_gondra_migrations` under migration-role control. An application with read-only workloads can use `SELECT` alone.

Set each process's `DATABASE_URL` with its own credentials using the deployment secret manager. Use the database hostname covered by the server certificate. For the Rust migration CLI, require TLS (`sslmode=require`) and install the server CA in the native TLS trust store. For the Go runtime, use `sslmode=verify-full` and the appropriate trusted CA for pgx. Set explicit pool limits per replica so aggregate connections leave capacity for administration and migrations. [Runtime configuration and observability](observability.md)

## Build and deploy

1. Generate and commit migration SQL and snapshots in development. Review the diff, including data backfills, lock duration, constraint changes, and whether the old and new applications can use the schema simultaneously.
2. In CI, regenerate the client, verify its diff, and compile the application. Deploy the exact migration directory and schema from that revision alongside the pinned CLI. Rehearse migration and application rollout using a recent staging copy.
3. Confirm that managed backups and point-in-time recovery meet the service's recovery requirements. For an independent logical backup, configure a libpq service with protected credentials and run the following commands. Restore into an empty, isolated database and exercise the application there.

   ```sh
   pg_dump --dbname=service=gondra_backup --format=custom --file=before-deploy.dump
   pg_restore --list before-deploy.dump
   pg_restore --dbname=service=gondra_restore --no-owner --exit-on-error --single-transaction before-deploy.dump
   ```

4. Run `gondra migrate status` and `gondra migrate deploy` using the migration credential. Each successful migration commits its DDL and its checksummed history record together. A session advisory lock serializes competing deploy jobs. Planned destructive changes require `--allow-destructive`. Verify the approved change and recovery plan before adding that flag to a specific deployment.
5. Run `gondra migrate status` again, apply the app role's table grants, and deploy the application with its runtime credential. Keep Studio and its local administrative session outside public routing. Monitor errors, slow queries, pool usage and application health during rollout.

Prefer additive schema changes for rolling deployments. Introduce new nullable fields or tables, roll out code that can use both versions, perform the backfill, switch readers, then remove obsolete structures in a later release. This also preserves the option to roll the application back independently.

## Upgrade and recover

When upgrading Gondra, update the CLI and runtime pins together, regenerate the client, and run the integration suite. Compare the schema and SQL proposed by the new compiler in staging before deploying. A successful `migrate deploy` retry skips already-recorded versions. If a deploy failed, inspect the reported SQL error and `migrate status`, correct the cause, and retry. Check recently changed rows and application invariants as well as the schema catalog.

For data loss or an incompatible application/schema combination, restore to a separate database, verify it, then plan the traffic switch. For a manually repaired migration boundary, `migrate resolve` reconciles a matching catalog and ledger after the operator checks the data. `migrate reset --force` recreates schema objects and discards their data. [Migration commands and recovery](migrations.md)

| Symptom | Check |
| --- | --- |
| TLS connection fails | The hostname, trusted CA, client-specific SSL mode, network reachability, and secret-manager binding |
| Runtime sees missing tables | The deployment revision, both roles' `search_path` and whether the expected migration committed |
| Migration checksum mismatch | Restore the original checked-in migration and snapshot. Put subsequent changes in a new migration. |
| Schema drift | Inspect `migrate diff` and `db pull`, identify the change owner, then reconcile the data and schema in staging. |
| Permission denied | The role used by this process, schema ownership, per-table rights and scratch-schema privileges for preview commands |
| Pool waits or timeouts | `client.Stats().Pool`, canceled contexts, actual PostgreSQL connection budget, and callers that keep rows or transactions open |

## Release packaging

The native build matrix targets Linux x64 and ARM64, macOS Intel and Apple Silicon, and Windows x64 and ARM64. Pull requests that affect packaging run tests and smoke-test the unpacked binaries. The smoke test initializes and validates a project whose path contains spaces and generates OpenAPI with the offline bundled plugin. The packaging script checks the release tag against `compiler/Cargo.toml`.

A published `v` release produces six standalone executables, six archives and the two package-manager manifests. The release job signs `SHA256SUMS` with the ephemeral GitHub Actions OIDC identity, verifies it, and publishes its Sigstore bundle last. The production Sigstore service records signing evidence in its transparency log. This includes the workflow identity for private repositories as well. The job needs GitHub `id-token: write` for signing and `contents: write` for uploading assets and advancing the stable distribution branch. CI candidates do not publish or sign releases.

The Rust verifier embeds a reviewed snapshot of Sigstore's production trust root. When Sigstore rotates signing infrastructure, refresh that public root from the authenticated Sigstore TUF repository and run the verifier interoperability tests before cutting a new release. [Pinned production trust source](https://github.com/sigstore/root-signing/blob/92988b212293232e4821a54d5dcf89029d80ad4b/targets/trusted_root.json)

```sh
python3 scripts/package_release.py --candidate --out target/dist
python3 -B scripts/test_release_manifests.py
cargo test --locked --bin gondra self_update::tests
```
