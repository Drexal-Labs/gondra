# API reference

The compiler generates concrete methods for the models, keys and scalar types in your schema. Inspect the exact signatures for your own generated package with `go doc -all ./db`. To inspect the product-vision example here, use `go doc -all ./examples/vision/db`.

| Entry point | Purpose |
| --- | --- |
| `db.Open`, `db.OpenWithOptions`, `db.New` | Connect using project settings, supply explicit telemetry/pool settings, or bind an existing executor |
| `client.Model.Create`, `CreateMany`, `Upsert` | Build single, batch and conflict-aware writes |
| `FindUnique`, `FindFirst`, `FindMany`, `Query`, `Count`, `Exists`, `Aggregate` | Read by keys or typed predicates, project results, count and aggregate |
| `Update`, `UpdateMany`, `Delete`, `DeleteMany` | Change one record by primary key or select records with typed predicates |
| `WithRelation`, `LoadRelation` | Eagerly load related rows with queries or populate records already in memory |
| `client.Transaction`, `client.Raw` | Use an atomic unit of work or execute parameterized PostgreSQL SQL |
| `client.Debug`, `client.Stats`, `client.Close` | Control local query logging, inspect counters and release an owned pool |

The generated [client guide](client.md) has executable API shapes for the checked-in schemas. [Observability](observability.md) documents structured events and OpenTelemetry. Run `gondra --help`, `gondra migrate --help` and `gondra db --help` for CLI flags and subcommands.
