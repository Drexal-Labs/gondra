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

Direct synchronization with `db push` omits migration history. For development databases that you also deploy from versioned migrations, use `migrate dev` to keep history and the catalog consistent. `db pull` validates its inferred schema against a regenerated catalog and reports unsupported constructs. The current language covers single-column and composite primary keys, Boolean partial indexes, composite unique indexes, PostgreSQL enums and scalar arrays. Existing views, partitions, triggers, generated columns and several PostgreSQL-specific DDL features require manual management outside the managed schema.

PostgreSQL requires a new enum label to be committed before it can be used as a default or stored in a row. Add the label and use it in separate migrations. Removing or reordering enum labels requires an explicit data migration.

## History, comparison and manual recovery

`gondra migrate history` lists the database’s committed versions with UTC application times and checksums. `migrate diff --from history --to schema` compares the final local migration snapshot with the declared schema. `database`, `schema` and `history` can be used as either endpoint. Diff only prints SQL.

For a manually applied next migration, run `gondra migrate resolve --applied 000002_name`. To record a manually reverted last version, use `--rolled-back 000002_name`. Resolution checks the contiguous checksummed version history and compares the live PostgreSQL catalog with the requested boundary. It only updates the migration ledger. Verify any manual data changes separately before recording a resolution.

Pull reconstructs physical table and column mappings, composite primary keys, simple Boolean partial indexes and one-to-one inverse fields. Existing junction tables are emitted as explicit models, preserving their columns, composite keys, foreign keys and indexes. Client-only settings such as the generator output directory or automatic update timestamps are supplied in application schemas.

`gondra migrate rollback 000002_name` reverses the latest applied version in one transaction, verifies the preceding catalog, and removes the ledger record. The forward migration remains pending for redeployment. The forward SQL must match Gondra’s generated migration and must have preserved previous column types and data. The inverse plan requires `--allow-destructive` if it drops any newly introduced data. PostgreSQL constraints can block rollback when subsequent data cannot satisfy an earlier version. Such failures leave the database and recorded history unchanged. Changes such as removing enum labels require manual recovery.

The catalog cannot recover application-only generator settings or the intention behind an `@updatedAt` field. Pull to a separate file when maintaining an existing annotated schema and reconcile those client settings in source.
