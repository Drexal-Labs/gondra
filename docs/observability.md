# Query telemetry and pool configuration

Gondra counts generated queries, times their complete execution through row consumption, and tracks database errors. The default client exports neither logs nor spans. Call `client.Debug(true)` to emit structured query events through Go's default `slog.Logger`. Call `client.Debug(false)` to turn verbose events off. A configured slow-query threshold can still emit warnings.

```go
client, err := db.OpenWithOptions(ctx, os.Getenv("DATABASE_URL"), runtime.Options{
    Logger: slog.New(slog.NewJSONHandler(os.Stderr, nil)),
    SlowQuery: 250 * time.Millisecond,
    MaxConns: 16,
    MinConns: 2,
    Tracer: otel.Tracer("my-application/database"),
})
if err != nil { return err }
defer client.Close()
```

Install your application's OpenTelemetry tracer provider/exporter to export spans. Gondra attaches its client span to the context passed to the database operation. Its structured events include the active trace and span IDs. `db.New(pool)` records operations from an existing pool. Call `db.New(runtime.Observe(pool, options))` to attach a custom logger or tracer to an existing executor. Transactional clients share the parent client's counters and settings.

`client.Stats()` returns completed statement count, batch count, errors, slow operations, and cumulative duration. A batch contributes its number of submitted statements and one operation duration. Errors count once per failed operation or batch. Stats include current connection use, pool size, acquires and canceled acquires when the supplied executor exposes pool statistics. Durations include waiting for connections and consuming results. Finish scanning or close raw rows to complete their telemetry.

Each structured event records the SQL operation, stable query ID, elapsed time, statement count, parameter count, slow flag, and a classified error code on failures. All parameter values are redacted. SQL text, literal values, connection URLs and raw error messages are omitted. Compare `runtime.QueryID(sql)` with an event to identify a known SQL template. OpenTelemetry uses the same bounded operation names and redaction. A batch is traced as a single database operation.

## Runtime configuration

`db.Open(ctx)` reads `gondra.toml` from the process working directory. `GONDRA_CONFIG` selects an explicit file. If `GONDRA_ENV` is unset, the `development` profile applies. The selected profile overrides individual base settings.

```toml
[database]
url = "${DATABASE_URL}"

[pool]
max_conns = 16
min_conns = 2

[logging]
queries = false
slow_query_ms = 250

[environments.test.pool]
max_conns = 4
```

The datasource environment variable overrides the configured URL. `db.Open(ctx, url)` overrides both. `GONDRA_QUERY_LOG`, `GONDRA_SLOW_QUERY_MS`, `GONDRA_POOL_MAX_CONNS` and `GONDRA_POOL_MIN_CONNS` override their file settings. `db.OpenWithOptions` replaces file/environment telemetry and pool options as a group, including explicit `Debug: false`. An empty URL passed to `OpenWithOptions` still resolves the datasource normally. Set the slow threshold to zero to disable slow-query events. DSN pool parameters are supported by pgx and explicit positive pool limits take precedence.

## Recovery and soak tests

The PostgreSQL recovery test interrupts a CLI process and terminates a PostgreSQL connection during transactional DDL. It verifies that partial columns and migration history roll back, existing records survive and retrying deploy applies the migration exactly once. A separate runtime test drops a live TCP connection after an uncommitted insert, then verifies rollback and retries through the pool.

```sh
go test -race ./integration -run 'TestInterruptedMigrationRetry|TestPoolRecoversAfterLostConnection|TestTelemetry' -count=1
GONDRA_SOAK=1 go test -race ./integration -run '^TestSoak$' -count=1 -v
```

The soak test defaults to 100,000 rows, eight workers and 30 seconds. `GONDRA_SOAK_ROWS`, `GONDRA_SOAK_WORKERS` and `GONDRA_SOAK_DURATION` control the workload. A fixed seed controls each worker's keys. Workers find and update users in PostgreSQL transactions, verify returned records and check final cardinality. Set Go's `-timeout` above the desired duration plus container startup time for longer runs.
