# Delivery roadmap

| Milestone | Deliverable | Acceptance check |
| --- | --- | --- |
| Compiler and language | Parser, type checking, mapped identifiers, generator settings and richer relations | Validate the product-vision schema and regenerate deterministic SQL and Go |
| Go client and runtime | Typed reads, CRUD, aggregation, relation loading and nested writes | Compile generated clients and exercise operations in a PostgreSQL container |
| Migration and introspection | Versioned SQL, deployment, drift, resolution and schema comparison | Replay migrations, repair verified history and retry an interrupted deployment |
| Seeding and configuration | Shared project configuration, named environments and Go seed entry points | Run a development seed twice, reset and reseed a disposable database |
| Observability | Structured logging, redaction, slow queries, pool metrics and tracing | Verify telemetry on success, cancellation and failure without disclosing values |
| Studio | Authenticated local records, schema, migration and activity views | Browse and edit a real row, reject a stale edit, confirm a delete |
| Release | Guides, API documentation, reproducible verification and packaged CLI | Run Rust tests, Go race tests, PostgreSQL integrations, benchmark smoke and package checks |

The initial PostgreSQL toolkit is recorded in `6ced853`. The expanded milestones use that implementation as their compatibility baseline. Public distribution requires publishing the repository and release artifacts through the repository owner's chosen channel.

## 0.2.0 candidate verification

| Milestones | Implementation and evidence |
| --- | --- |
| 1–2. Compiler and schema | `compiler/src/schema/`, `postgres.rs`, `docs/grammar.md` and `examples/vision/schema.gondra`. The four-model example validates, named and cyclic relations compile, and the AddressSanitizer/libFuzzer smoke completed 256 runs. |
| 3–5. Generated Go API and runtime | `compiler/src/generator/`, `runtime/` and `integration/vision_client_test.go`. Real PostgreSQL round trips cover projections, aggregates, nested rollback, one-to-one and many-to-many loading, composite keys and raw CTE/window queries. |
| 6–7. Migrations and introspection | `compiler/src/migration/` and `integration/migration_vision_test.go`. PostgreSQL tests cover mapped identifiers, partial indexes, pull, history comparisons, resolution and verified rollback. Direct push and status remain covered by lifecycle tests. |
| 8. Configuration and seeding | `compiler/src/config.rs`, `runtime/config.go`, `compiler/src/init.rs` and `examples/basic/seed/`. A fresh external Go module generated a client, applied an initial migration, ran its seed twice and returned one seeded user. |
| 9. Observability | `runtime/observability.go` and `integration/telemetry_test.go`. Integration tests exercise redacted query events, parented OTel spans, slow/error counters and pool statistics. |
| 10. Reliability and benchmarking | `integration/interruption_test.go`, `integration/soak_test.go`, `fuzz/` and `benchmarks/`. Tests cover CLI termination and connection loss during DDL. A 30-second run with 100,000 rows and eight workers completed with the expected final row count. The benchmark guide documents the six-library comparison and measurement flags. |
| 11. Studio | `compiler/src/studio/` and `integration/studio_test.go`. Browser checks covered desktop/mobile records navigation. HTTP and PostgreSQL integration verified session authentication, write-mode enforcement, stale-edit rejection and confirmed deletion. |
| 12. Documentation and distribution | The repository includes the architecture, schema, API, configuration, Studio, production and testing guides. Native Linux packaging and version validation ran locally. The release workflow runs native builds when a release is published. |

### Remaining release actions and boundaries

The repository owner chooses the release tag, publication date and repository visibility. Pull requests affecting release packaging run the archives on native Linux, macOS and Windows runners. Boolean-column partial indexes are supported by the schema grammar. Other PostgreSQL predicate expressions require separate SQL management. An explicit junction model handles many-to-many endpoints with composite primary keys. Introspection reconstructs physical structures; generator settings and application-managed update timestamps belong to project source.
