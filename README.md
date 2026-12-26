# Gondra

Gondra generates a typed Go client and PostgreSQL DDL from a declarative schema. The Rust compiler runs during development. The application uses the generated Go package and a small pgxpool runtime.

## Try the example

Install stable Rust, Go 1.25 or later, and Docker. From the repository root, build the CLI and generate the example client.

```sh
cargo install --locked --path compiler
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

Set `GONDRA_CHECKOUT` to the absolute path of your Gondra checkout when testing an unpublished revision. From an empty application directory, initialize a Go module, scaffold Gondra, and generate the client.

```sh
go mod init example.com/library
gondra init
gondra validate
gondra generate
go mod edit -replace "github.com/Drexal-Labs/gondra=${GONDRA_CHECKOUT}"
go mod tidy
```

Point `DATABASE_URL` at a fresh application database, then run the first migration and seed. The starter seed upserts a user through your own generated client.

```sh
gondra migrate dev --name initial
gondra db seed
gondra studio
```

Open the local session link printed by Studio to browse the new record, inspect its schema and see the applied migration. `gondra studio --write` enables confirmed editing on a development database.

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
