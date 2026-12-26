# Project configuration and seeding

## Initialize an application

```sh
gondra init myapp --module example.com/myapp --non-interactive
cd myapp
gondra install --tidy
# Set DATABASE_URL to the PostgreSQL URL for this project.
gondra migrate dev --name initial
gondra db seed
go run ./cmd/example
```

A new project includes `schema/schema.gondra`, `gondra.toml`, `db/client.go`, `db/schema.sql`, `migrations/`, `seed/main.go` and `cmd/example/main.go`. The example opens the generated client and prints the current database name. The seed upserts a demonstration account. `init` parses and validates the schema, compiles the Go client, runs `gofmt`, and pins the Go runtime module to the CLI version in a new `go.mod`. `install --tidy` resolves dependencies and records their Go checksums. When testing an unpublished revision, use `go mod edit -replace "github.com/Drexal-Labs/gondra=/absolute/path/to/checkout"` before installation.

Use `--interactive` for a module-path prompt when creating a module. `--module` supplies the name directly. In an existing Go project, `init` preserves `go.mod`, `go.sum`, the schema, custom config, examples and seed program. It reuses a root `schema.gondra` when one exists, checks that previously generated client files match, and reports a conflict before replacing handwritten files. An existing custom schema gets a database connection example. Write the seed logic for its models in `seed/`. Run `gondra install --tidy` after adding generated code to an existing module.

## Settings

The CLI and Go runtime look for `gondra.toml` in the working directory. Set `GONDRA_CONFIG` to an explicit path, or pass `--config` to the CLI. Existing projects can continue using a schema and environment variables alone.

```toml
[project]
name = "myapp"
module = "example.com/myapp"
version = "1.0.0"
description = "Go service backed by PostgreSQL"

[paths]
schema = "schema/schema.gondra"
client = "db"
migrations = "migrations"

[database]
provider = "postgresql"
url = "${DATABASE_URL}"

[seed]
package = "./seed"

[studio]
port = 5555
write = false

[compiler]
gofmt = "gofmt"

[pool]
max_conns = 12
min_conns = 1

[logging]
queries = false
slow_query_ms = 250

[environments.test.database]
url = "${TEST_DATABASE_URL}"

[environments.test.seed]
package = "./fixtures/testseed"
```

`project.module` supplies the default Go module path during initialization. `database.provider` supports `postgresql`. `studio.port = 0` requests an available loopback port. `compiler.gofmt` accepts an executable on `PATH` or a path relative to the config. The optional `[plugins]` table accepts `registry`, `public_key`, and `cache` for the plugin manager. Projects using only the Go runtime need no registry configuration.

Select a profile with `--env test` or `GONDRA_ENV=test`. The default is `development`. Profile keys override individual base settings. A named environment other than `development` must exist in a configuration file when one is loaded. Paths resolve relative to the configuration file. Explicit CLI paths resolve from the calling directory and override configured paths. When no client path is configured, the `generator client` output resolves from the schema directory. Database-independent commands can run without the database secret. If the schema's datasource environment variable is already set, it takes precedence over the configured URL. Unset it when selecting a profile that should supply a different URL.

Use `gondra --json validate` for a structured status, model count and foreign-key cycle groups. Validation accepts PostgreSQL foreign-key cycles. `gondra format --check` exits unsuccessfully when the file requires formatting. Run `gondra format` to apply it. The formatter preserves comments and checks that parsing the formatted result produces the same schema.

In an existing Go module, initialization preserves the dependencies declared in your `go.mod`. If the Gondra runtime is missing, add the version matching `gondra version` (for example, `gondra add github.com/Drexal-Labs/gondra@v0.2.0`), then run `gondra install --tidy`. New modules created by the CLI already have the version pinned.

## Go seeds

The seed is a normal executable with access to the project's Go dependencies and the selected database environment. An existing custom seed or config is preserved. With a custom schema, adapt the example's model and fields. Use upserts or stable keys to make repeat runs idempotent.

```sh
gondra db seed
gondra --env test db seed
gondra migrate reset --force --seed
```

Reset drops data and replays migrations before starting the seed. A failed seed exits unsuccessfully and prints its diagnostics on stderr. Gondra redacts PostgreSQL connection URLs, password assignments, and the configured datasource password from seed output. Wrap dependent seed writes in one Go transaction when they must commit together. Only run seed programs from projects you trust.

The repository's [basic seed](../examples/basic/seed/main.go) upserts one example user. Run it with `gondra --config examples/basic/gondra.toml db seed` against the migrated basic database.
