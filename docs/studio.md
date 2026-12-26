# Gondra Studio

Start Studio from a configured project, or run it on the basic example with `gondra --config examples/basic/gondra.toml studio`. Open the session link printed in your terminal. Stop the process with Ctrl+C. Use `--port 0` to request an available local port.

- **Database** lists the tables visible to the PostgreSQL role. Search for a table, search records, add an exact-value or SQL NULL filter, sort by a column header, and page through the results.
- **Records** opens a row inspector. The editor preserves PostgreSQL text representations of large integers, decimals, dates and arrays. Use the NULL control for a database null.
- **Schema** shows column types, primary keys, indexes and constraints. **Relationships** follows the actual foreign keys to their source or target tables. **Schema map** shows the tables and column-level links across the schema.
- **Migrations** reads names, checksums and application times from Gondra's history table. **Activity** reads current-session information visible to the database role, including elapsed time and wait category. Refresh to capture another snapshot.

By default the session is read-only. Use `gondra studio --write` on a database where you intend to edit records. Both updates and deletes require the complete primary key and the row version originally read. A concurrent change produces a conflict and leaves the other editor's changes intact. Deletes also require typing the table name. PostgreSQL roles and constraints still govern every operation.

Studio binds to IPv4 loopback. A new random bearer credential is generated for each process; the browser reads it from the link fragment and stores it for that browser tab. Keep the session link private. The API checks the host, checks the browser origin for edits, and requires authentication before returning data. The database URL stays inside the CLI process. Studio is a local development tool; use the generated client's telemetry for application monitoring.
