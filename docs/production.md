# Deploying Gondra with PostgreSQL

## Install matched versions

Use the same release for the compiler that generates application code, the migration CLI in the deployment job, and the Go runtime linked into the application. Run the following commands in the application module after generating the client. They use `v0.2.0` as an example release tag. They work once that tag and its release assets are available.

```sh
tag=v0.2.0
go get "github.com/Drexal-Labs/gondra/runtime@$tag"
go mod tidy
```

Download the archive for your operating system and CPU from the repository's GitHub Releases page. The archive's suffix is the Rust host target. Linux builds use Ubuntu 24.04, glibc and system OpenSSL. macOS and Windows builds use the operating system's TLS stack. Download `SHA256SUMS` from the same release and verify your archive before unpacking. On Linux, from the download directory:

```sh
sha256sum --check --ignore-missing SHA256SUMS
tar -xzf "gondra-$tag-x86_64-unknown-linux-gnu.tar.gz"
./gondra --version
```

On macOS, compare `shasum -a 256 <archive>` with the corresponding line in `SHA256SUMS`. On Windows, compare `Get-FileHash -Algorithm SHA256 <archive>` and extract the ZIP. Install the verified executable in the deployment job's `PATH`. To build from the tagged source on another platform:

```sh
cargo install --locked --git https://github.com/Drexal-Labs/gondra.git --tag "$tag" gondra
```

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

Pull requests that change the CLI manifest or release packaging build candidate archives on native Linux, macOS and Windows runners. Each runner extracts its archive and validates the four-model example with the packaged CLI. Publishing a GitHub release with a `v` tag runs the same packaging jobs and then attaches the release assets. It verifies the tag against `compiler/Cargo.toml`, builds with the locked dependencies, runs the executable's version command, and attaches three archives plus `SHA256SUMS`. The publishing job needs permission to upload assets to that release. A local package can be checked without publishing:

```sh
python3 scripts/package_release.py --tag v0.2.0 --out target/dist
```
