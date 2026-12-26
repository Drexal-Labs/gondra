# Project configuration and seeding

The CLI and Go runtime look for `gondra.toml` in the working directory. Set `GONDRA_CONFIG` to an explicit path, or pass `--config` to the CLI. Existing projects can continue using a schema and environment variables alone.

```toml
[paths]
schema = "schema.gondra"
client = "db"
migrations = "migrations"

[database]
url = "${DATABASE_URL}"

[seed]
package = "./seed"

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

Select a profile with `--env test` or `GONDRA_ENV=test`. The default is `development`. Profile keys override individual base settings. Paths resolve relative to the configuration file. Explicit CLI paths resolve from the calling directory and override configured paths. When no client path is configured, the `generator client` output resolves from the schema directory. Database-independent commands can run without the database secret. If the schema's datasource environment variable is already set, it takes precedence over the configured URL. Unset it when selecting a profile that should supply a different URL.

Use `gondra --json validate` for a structured status, model count and foreign-key cycle groups. Validation accepts PostgreSQL foreign-key cycles. `gondra format --check` exits unsuccessfully when the file requires formatting. Run `gondra format` to apply it. The formatter preserves comments and checks that parsing the formatted result produces the same schema.

## Go seeds

In a Go module, `gondra init` creates the starter schema, project config and a Go seed that calls the generated client. The seed is a normal executable with access to the project's Go dependencies and the selected database environment. An existing custom seed or config is preserved. With a custom schema, adapt the example's model and fields. Use upserts or stable keys to make repeat runs idempotent.

```sh
gondra db seed
gondra --env test db seed
gondra migrate reset --force --seed
```

Reset drops data and replays migrations before starting the seed. A failed seed exits unsuccessfully and prints its diagnostics on stderr. Wrap dependent seed writes in one Go transaction when they must commit together. Only run seed programs from projects you trust.

The repository's [basic seed](../examples/basic/seed/main.go) upserts one example user. Run it with `gondra --config examples/basic/gondra.toml db seed` against the migrated basic database.
