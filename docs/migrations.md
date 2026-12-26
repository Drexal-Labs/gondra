# PostgreSQL migrations

Each schema uses the database URL from its datasource, or `DATABASE_URL` by default. Commands manage the current PostgreSQL schema on that connection. Use a dedicated schema with the objects you intend Gondra to own. The basic and blog examples each include a baseline migration for a fresh database.

| Command | Effect |
| --- | --- |
| `gondra migrate diff` | Print SQL that would transform the live database into the declared schema. |
| `gondra migrate dev --name add_email` | Check history and drift, apply pending versions, generate the next migration, then apply it on the development database. |
| `gondra migrate deploy` | Check history and apply pending migration directories in sequence. |
| `gondra migrate status` | Check file checksums and the live catalog, then list applied and pending versions. |
| `gondra migrate reset --force` | Delete the tracked schema objects and their data, then replay the migration history. |
| `gondra db pull` | Print a schema inferred from PostgreSQL. Supply `--out file.gondra` to write it. |
| `gondra db push --preview` | Preview direct schema synchronization. Omit `--preview` to apply it. |

Add `--schema path/to/schema.gondra` to select the schema. Migration files default to a sibling `migrations/` directory. The migration commands accept `--migrations PATH` to override it.

## Review and deployment

Each version includes `migration.sql` and a `schema.json` catalog snapshot with the SQL checksum. Commit both files. Deploy reads these files and verifies the resulting PostgreSQL catalog before recording the version. A session advisory lock serializes CLI operations for the same database and schema. Each migration commits its DDL and history entry in the same transaction.

Inspect the preview before changes that drop tables, columns, enum types or convert existing values. Dev, deploy and push require `--allow-destructive` for those plans. A renamed column appears as a drop and an addition. To preserve its data, add the new nullable column in one migration, backfill it through the application or reviewed SQL, then enforce the new constraints and remove the old column in subsequent migrations.

When a migration fails, PostgreSQL rolls back its DDL and history entry. Previous committed versions remain applied. Inspect the PostgreSQL diagnostic and `migrate status`, correct the data or prerequisite, and rerun `migrate deploy`. Keep applied migrations immutable. Restore edited files from version control if checksum validation fails.

## Scope and permissions

Development previews and introspection create a short-lived scratch schema in a transaction so PostgreSQL can normalize types, constraints, indexes and defaults. The database role needs CREATE on the database for these commands. Deploy needs DDL permission on the managed schema. Status reads the catalog and history. The connection's TLS configuration uses the operating system trust store.

Direct synchronization with `db push` omits migration history. For development databases that you also deploy from versioned migrations, use `migrate dev` to keep history and the catalog consistent. `db pull` validates its inferred schema against a regenerated catalog and reports unsupported constructs. The current language covers single-column primary keys, composite unique indexes, PostgreSQL enums and scalar arrays. Existing views, partitions, triggers, generated columns and several PostgreSQL-specific DDL features require manual management outside the managed schema.

PostgreSQL requires a new enum label to be committed before it can be used as a default or stored in a row. Add the label and use it in separate migrations. Removing or reordering enum labels requires an explicit data migration.
