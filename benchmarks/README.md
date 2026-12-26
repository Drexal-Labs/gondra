# PostgreSQL benchmarks

Run from the repository root with Docker running. Each benchmark starts an isolated Testcontainers PostgreSQL 17 instance. Its image digest is pinned in `integration/testdb`. The comparison adapters live in a separate Go module to keep their dependencies out of the Gondra runtime.

```sh
go test ./benchmarks -run '^$' -bench . -benchmem -count 10 > baseline.txt
(cd benchmarks/comparison && go test . -run '^$' -bench . -benchmem -count 10) > comparison.txt
```

For a smoke run, replace `-count 10` with `-benchtime=1x`. To compare revisions, run the same command again on the same host, save the second run to another file, then run `benchstat baseline.txt candidate.txt`. Install benchstat with `go install golang.org/x/perf/cmd/benchstat@latest`. Record the commits, Go version, PostgreSQL image digest, CPU, Docker/network setup, pool settings, and benchmark flags alongside published results.

## Workloads

| Suite | Implementations | Workloads |
| --- | --- | --- |
| `BenchmarkFindUnique` | Gondra, pgx | Indexed email lookup among 10,000 users, reading three fields through the same warm pool |
| `BenchmarkMutations` | Gondra, pgx | Insert, 16-row batch insert, update, delete, transactional lookup, concurrent updates to 16 contended rows |
| `BenchmarkRelationships` | Gondra, pgx | Load 64 posts for 16 parents and join author records for the same posts |
| `BenchmarkLookupCost` | Gondra, PostgreSQL | Client-side parameterized SQL construction and server-side execution of an indexed lookup |
| `BenchmarkPostgres` in `comparison` | Gondra, pgx, sqlc, Ent, GORM, Bun | Primary-key lookup, a 100-row ordered page and concurrent primary-key reads |
| `BenchmarkLoadAuthors` in `comparison` | Gondra, pgx, sqlc, Ent SQL builder, GORM, Bun | Attach complete authors to 100 in-memory posts with 50 distinct foreign keys in one join |
| `BenchmarkWrites` in `comparison` | Gondra, pgx, sqlc, Ent, GORM, Bun | Insert, 32-row batch insert, update, delete, transactional lookup and contended updates |

Read comparisons operate on the same table, indexes and seeded data. The Go clients share one pgxpool. Ent, GORM and Bun use pgx's `database/sql` bridge to that pool. Write workloads reset their fixtures outside the measured operation. The comparisons measure each library's native implementation of the same operation. Generated SQL and object allocation strategies can differ across libraries. The Gondra and raw pgx relationship paths issue one query per relation. The raw path joins an `unnest` of keys and the generated path joins the parent keys as `VALUES`.

`BenchmarkLoadAuthors` starts with 10,000 users. Each timed call joins the same 100 parent keys to the user table, scans all four author fields, and attaches a result to every post in parent order. The Ent path uses its SQL selector and driver for this explicit join. SQLc uses its generated `AuthorsByParent` query. The suite checks the populated parents and reports queries per operation.

The lookup reports latency in ns/op and ms/op, throughput in ops/s, and allocations. `roundtrips/op` counts PostgreSQL `ReadyForQuery` responses during a separate warmed synchronous lookup, with protocol tracing disabled during the timed loop. The batch benchmark also reports rows/s. `BenchmarkLookupCost/server_execution` reports PostgreSQL's execution time from `EXPLAIN (ANALYZE, TIMING OFF, FORMAT JSON)` as `server-ms/op`. Its ordinary `ns/op` includes the EXPLAIN request and decoding. `client_build_only` measures construction of a dynamic query without connecting to a server. End-to-end lookup times include pool, network and decoding costs.

## Profiling

```sh
go test ./benchmarks -run '^$' -bench 'BenchmarkFindUnique/gondra$' -benchtime 10s -cpuprofile cpu.out -memprofile mem.out
go tool pprof cpu.out
go tool pprof -alloc_space mem.out
```

## Regenerating comparison clients

The sqlc and Ent clients are checked in so the benchmarks can run with Go and Docker alone. From `benchmarks/comparison`, regenerate with `sqlc generate` (sqlc v1.32.0) and `GOTOOLCHAIN=go1.25.11 go tool ent generate ./ent/schema`. The compiler version for Ent is pinned in that module's `go.mod`; its code-loading dependencies are compatible with Go 1.25. Generate the Gondra example clients from the repository root using `gondra generate --schema examples/basic/schema.gondra` and `gondra generate --schema examples/blog/schema.gondra`.
