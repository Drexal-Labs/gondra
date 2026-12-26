# Gondra

[![Go 1.25 or later](https://img.shields.io/badge/Go-1.25%2B-007D9C?logo=go&logoColor=white)](go.mod)
[![MIT license](https://img.shields.io/badge/License-MIT-3B755F)](LICENSE)

Gondra is a schema-first PostgreSQL toolkit for Go. Define your models in a `.gondra` file, generate a typed client, and commit the SQL migrations alongside your code. The CLI is written in Rust. Your application imports the generated Go package and talks to PostgreSQL through pgxpool.

[Quickstart](#quickstart) · [Examples](examples) · [Documentation](#documentation) · [Contributing](#contributing)

## From schema to Go

Declaring `email` as unique gives the generated Go client a `ByEmail` method.

```text
model User {
  id    UUID    @id @default(uuid())
  email String  @unique
  name  String?
}
```

```go
func findUser(ctx context.Context, client *db.Client, email string) (*db.User, error) {
	return client.User.FindUnique().ByEmail(ctx, email)
}
```

The client also supports typed filters, eager loading, nested writes, and transactions. [Blog schema](examples/blog/schema.gondra) · [Go client guide](docs/client.md)

## Quickstart

Build the CLI from source with stable Rust and Go 1.25 or later. On Linux, install a C toolchain, CMake, pkg-config, and the OpenSSL development headers. You can validate a schema and generate its Go client before starting PostgreSQL.

```sh
git clone https://github.com/Drexal-Labs/gondra.git
cd gondra
cargo install --locked --path compiler
gondra validate --schema examples/basic/schema.gondra
gondra generate --schema examples/basic/schema.gondra
```

The generated client and SQL schema are in `examples/basic/db/`. To try them, set `DATABASE_URL` to a fresh local PostgreSQL database, or start one with Docker.

<details>
<summary>Start PostgreSQL 17 with Docker</summary>

```sh
db_container=$(docker run --rm -d -p 127.0.0.1::5432 \
  -e POSTGRES_PASSWORD=gondra postgres:17-alpine)
until docker exec "$db_container" pg_isready -h 127.0.0.1 -U postgres >/dev/null; do sleep 1; done
db_addr=$(docker port "$db_container" 5432/tcp)
export DATABASE_URL="postgresql://postgres:gondra@${db_addr}/postgres?sslmode=disable"
```

Run `docker stop "$db_container"` when you're done.

</details>

Apply the example migration and run the demo from the repository root.

```sh
gondra migrate deploy --schema examples/basic/schema.gondra
go run ./examples/basic/demo
```

The demo inserts a user, reads it back by email, and prints the UUID assigned by PostgreSQL. To browse that row, run `gondra studio --config examples/basic/gondra.toml` and open the local session link. [Demo source](examples/basic/demo/main.go) · [Studio guide](docs/studio.md)

## Start your own project

From the repository root, scaffold a sibling Go module. The `replace` directive tells Go to use the runtime from the same checkout as your source-built CLI.

```sh
gondra init ../library --module example.com/library --non-interactive
cd ../library
go mod edit -replace "github.com/Drexal-Labs/gondra=../gondra"
gondra install --tidy
```

Edit `schema/schema.gondra`, then run `gondra dev` to regenerate the client as you work. With `DATABASE_URL` pointing at a fresh database for **this project**, run `gondra migrate dev --name initial` and `gondra db seed`. Commit the generated client and migrations with your schema changes. [Project configuration](docs/configuration.md)

<details>
<summary>Common CLI commands</summary>

| Task | Command |
| --- | --- |
| Check the project and its PostgreSQL connection | `gondra doctor --database` |
| Preview schema changes | `gondra migrate diff` |
| Apply committed migrations in CI | `gondra migrate deploy --non-interactive` |
| Inspect the database or open a SQL session | `gondra db inspect` · `gondra db connect` |
| Manage Go dependencies | `gondra add <module>` · `gondra remove <module>` · `gondra list` |
| Check for a signed CLI release | `gondra update --cli --check` |
| Install the bundled OpenAPI generator | `gondra plugin add @gondra/generator-openapi --offline` |
| Generate shell completions | `gondra completion bash` |

Use `gondra --help` for the full command list and `--json` for machine-readable results. `gondra update` updates project dependencies. `gondra update --cli` updates the executable from a signed release.

</details>

## Documentation

| Topic | Guides |
| --- | --- |
| Models, queries, and relations | [Schema language](docs/grammar.md) · [Client API](docs/api.md) · [Multi-model example](examples/vision/schema.gondra) |
| Database workflows | [Migrations and drift detection](docs/migrations.md) · [Configuration and seeds](docs/configuration.md) · [Studio](docs/studio.md) |
| Operating Gondra | [Installation and deployment](docs/production.md) · [Logging, metrics, and tracing](docs/observability.md) · [Plugins](docs/plugins.md) |
| Project internals | [Architecture](ARCHITECTURE.md) · [Benchmarks](benchmarks/README.md) · [Roadmap](ROADMAP.md) · [Changelog](CHANGELOG.md) |

## Contributing

Bug reports are welcome. Include the smallest schema or command that reproduces the problem and the output of `gondra version`. [Open an issue](https://github.com/Drexal-Labs/gondra/issues)

For code changes, run the Rust tests and the Go race suite. The database integration tests start disposable PostgreSQL containers using Docker. [Contribution guide](CONTRIBUTING.md) · [Testing guide](TESTING.md)

```sh
cargo test --locked --workspace
go test -race ./...
```

## License

Gondra is distributed under the [MIT License](LICENSE).
