# Gondra

Gondra generates a typed Go client and PostgreSQL DDL from a declarative schema. The Rust compiler runs during development. The application uses the generated Go package and a small pgxpool runtime.

## Try the example

Install Go 1.25 or later and Docker for the example. Use the [standalone CLI](docs/production.md) when release binaries are available. To build from the checkout, install stable Rust and run `cargo install --locked --path compiler`. From the repository root, generate the example client.

```sh
gondra validate --schema examples/basic/schema.gondra
gondra generate --schema examples/basic/schema.gondra
```

Start a fresh local PostgreSQL database for the example.

```sh
docker run --name gondra-example --rm -d -p 127.0.0.1:55432:5432 \
  -e POSTGRES_USER=gondra -e POSTGRES_PASSWORD=gondra -e POSTGRES_DB=gondra \
  postgres:17-alpine
until docker exec gondra-example pg_isready -U gondra >/dev/null; do sleep 1; done
export DATABASE_URL='postgresql://gondra:gondra@127.0.0.1:55432/gondra?sslmode=disable'
gondra migrate deploy --schema examples/basic/schema.gondra
go run ./examples/basic/demo
```

The demo creates a user and reads it back by email. Its output includes the UUID assigned by PostgreSQL. Run `docker stop gondra-example` to discard the example database.

```go
saved, err := client.User.Create().SetEmail("philip@example.com").SetName("Philip").Save(ctx)
if err != nil {
    return err
}
found, err := client.User.FindUnique().ByID(ctx, saved.ID)
```

The generated Go package and SQL live in the adjacent `db/` directory. The `--schema` and `--out` options override those paths.

## Start a new Go project

The standalone CLI needs Go 1.25 or later to build application code. The [installation guide](docs/production.md) covers binary installs and releases. To build an unpublished revision, use `cargo install --locked --path compiler` from the checkout.

```sh
gondra init library --module example.com/library --non-interactive
cd library
gondra validate
gondra generate
```

Initialization creates the Go module, config, schema, migrations directory, generated client, seed and a small application in `cmd/example`. For development against an unpublished revision, point Go at your local source checkout before resolving dependencies.

```sh
go mod edit -replace "github.com/Drexal-Labs/gondra=/absolute/path/to/gondra"
```

Run `gondra install --tidy` to resolve the generated client dependencies for either installation.

Point `DATABASE_URL` at a fresh application database, then run the first migration and seed. The starter seed upserts a user through your own generated client.

```sh
gondra migrate dev --name initial
gondra db seed
gondra studio
```

Open the local session link printed by Studio to browse the new record, inspect its schema and see the applied migration. `gondra studio --write` enables confirmed editing on a development database.

## CLI workflows

| Command | Behavior |
| --- | --- |
| `gondra dev` | Validate and regenerate on schema edits in a terminal. Use `--once` for one pass or `--watch` to watch in a script. |
| `gondra doctor --database` | Check the module, formatter, schema and PostgreSQL connection. Omit `--database` to run offline. |
| `gondra add example.com/module@v1.2.3`, `gondra remove example.com/module` | Add or remove one module using the Go toolchain. |
| `gondra install`, `gondra list` | Download dependencies or list the resolved Go graph. Pass `install --tidy` to reconcile imports with `go.mod` first. |
| `gondra update [MODULE...]` | Update the selected modules, or all direct requirements if none are named. |
| `gondra update --cli --check` | Check the official release channel. Omit `--check` to verify and install. Use `--to VERSION` to select a release. |
| `gondra db inspect`, `gondra db connect` | Print the live catalog or start a SQL session. `db connect --command 'select 1'` also works in CI. |
| `gondra db reset --force` | Reset the managed database and replay its migrations. Add `--seed` to run the project seed. |
| `gondra plugin add @gondra/generator-openapi` | Install the signed bundled OpenAPI generator. Run `gondra generate` to write its output. See the [plugin guide](docs/plugins.md). |
| `gondra completion bash` | Print a completion script. Bash, Zsh, Fish, PowerShell and Elvish are supported. |

`gondra list` uses the active Go workspace. Commands that change dependencies operate on the nearest module with `GOWORK=off`, so they use that module’s `go.mod` replacements and keep the edit scoped to one application. Go’s proxy, checksum, and authentication settings apply. They report changes to direct and indirect requirements. A failed resolution leaves the module files intact. `--json` returns machine-readable results, `--quiet` suppresses status messages, and `--non-interactive` disables prompts.

## Evolving a schema

Edit the schema, preview its PostgreSQL changes, then create a migration on your development database. Commit the resulting migration directory and the regenerated Go client together.

```sh
gondra migrate diff --schema examples/basic/schema.gondra
gondra migrate dev --schema examples/basic/schema.gondra --name add_field
gondra generate --schema examples/basic/schema.gondra
```

The [blog example](examples/blog/schema.gondra) includes foreign keys, an enum, an array, JSONB, a decimal and a composite index. The [Go client guide](docs/client.md) covers filtering, mutations, transactions and relationship loading. The [migration guide](docs/migrations.md) covers deploys, schema drift and recovery.

## Verification

```sh
cargo test --locked --workspace
go test -race ./...
go test ./benchmarks -run '^$' -bench . -benchmem -count=10
```

Integration tests and benchmarks start disposable PostgreSQL containers. The lookup benchmark exercises the generated client and raw pgx on the same pool, schema, data and connection settings. Use `benchstat` on repeated runs before drawing performance conclusions.

The [benchmark guide](benchmarks/README.md) includes the separate comparison module for sqlc, Ent, GORM and Bun.

## Guides

- [Schema grammar, types and physical mappings](docs/grammar.md)
- [Product-vision example](examples/vision/schema.gondra) and [generated client API](docs/api.md)
- [Configuration and Go seeds](docs/configuration.md)
- [Studio records, schema map and query activity](docs/studio.md)
- [Structured monitoring and OpenTelemetry](docs/observability.md)
- [Production deployment and troubleshooting](docs/production.md)
- [Architecture](ARCHITECTURE.md), [roadmap](ROADMAP.md), [verification](TESTING.md), [contributing](CONTRIBUTING.md) and [changelog](CHANGELOG.md)
