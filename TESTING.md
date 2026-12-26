# Verification

Run the compiler, regeneration and database suites from the repository root.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo run --locked -- generate --schema examples/basic/schema.gondra
cargo run --locked -- generate --schema examples/blog/schema.gondra
git diff --exit-code -- examples/basic/db examples/blog/db
go test -race ./...
go test ./benchmarks -run '^$' -bench . -benchtime=1x
(cd benchmarks/comparison && go test -run '^$' -bench . -benchtime=1x)
```

The Go integration suite builds the CLI as needed and starts isolated real PostgreSQL containers. The compiler suite includes generated schema mutations and snapshots. The benchmark module uses the same database fixture for six implementations. See [the benchmarking guide](benchmarks/README.md) for repeated samples, profiling and measurement boundaries.

## Extended checks

```sh
cargo run --locked -- validate examples/vision/schema.gondra --json
cargo run --locked -- generate examples/vision/schema.gondra
go test -race ./integration -run 'TestStudioAndSeed|TestVisionClient|TestInterruptedMigrationRetry' -count=1
GONDRA_SOAK=1 go test -race ./integration -run '^TestSoak$' -count=1 -v
python3 scripts/package_release.py --tag v0.2.0 --out target/dist
```

The [coverage-guided fuzz target](fuzz/README.md) has a bounded run and a longer time-budget mode. [Observability](docs/observability.md) describes the soak dataset and controls. For Studio browser verification, open its authenticated local session, browse a table, switch to its schema and relationship views, and inspect the applied migrations. Use a disposable PostgreSQL database for interactive edit and delete tests.
