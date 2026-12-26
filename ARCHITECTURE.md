# Gondra architecture

The Rust executable handles development and deployment. Applications compile the generated Go package and import the pgx runtime. The schema is the interface between these components.

| Component | Input | Output and ownership |
| --- | --- | --- |
| Schema frontend | UTF-8 Gondra source | Tokens with source spans, syntax tree, validated schema IR with resolved types, keys and relations |
| PostgreSQL backend | Validated IR | Quoted PostgreSQL DDL, physical table and column names |
| Go generator | Same IR | Formatted Go code with model-specific query, mutation and relation APIs |
| Go runtime | Generated query shapes, bind values and caller context | pgx execution, typed scans, pool lifecycle, transaction boundaries and telemetry |
| Migration engine | Live catalog, migration snapshots and declared schema | Ordered SQL plans, checksummed history and transactional DDL |
| Development CLI | Arguments, project configuration and environment | Generated files, migration commands, Go seed processes and local Studio sessions |

## Interface contracts

A schema field has a Go-facing name and a physical PostgreSQL name. SQL generation, introspection and code generation must agree on the physical name. Both generators consume the same schema IR. A source error must preserve its location. Generating Go or validating a schema works offline.

The generated package binds the runtime executor to a pool or transaction. Query values use bind parameters. The query and mutation builders own each operation's values. Transactions pass a client bound to the same connection. Completed migration entries describe the exact resulting PostgreSQL catalog. Retrying a failed migration begins at the first unapplied version.

## Development tooling

The project configuration lives in `gondra.toml`. CLI paths resolve relative to the configuration file. The compiler emits source that can run in a Go-only application. Go seeds run as ordinary Go programs against the chosen environment. Studio is an embedded local HTTP interface in the CLI and reads from PostgreSQL directly.

Studio has three surfaces: a table navigator, a records grid and a schema inspector. The palette uses ink #172941, indigo #424ea1, ice #eff3fa, white #ffffff and red #a7323e for destructive actions. System sans typography with local Inter for controls and a monospace stack for values keeps the console usable offline. Data and navigation stay left aligned; the grid occupies the available width. The relationship view uses actual catalog foreign keys.

## Engineering risks and checks

- Existing snapshots and source schemas must survive schema IR extensions. Keep backwards-compatible deserialization and exercise both existing example migrations.
- Nested writes, retries and concurrent editors can otherwise leave partial updates. Use transactions, PostgreSQL locks and row-version checks. Test rollback with a real PostgreSQL server.
- Introspection can misrepresent database objects. Compare reconstructed schemas against the actual catalog and surface unsupported structures.
- Logging bind values or arbitrary raw SQL can expose credentials. Keep monitoring metadata redacted and configurable.
- Studio processes have database access. Bind the server to loopback, authenticate each data request, validate origins and confirm destructive actions against the current record.
