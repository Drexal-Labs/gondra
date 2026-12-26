# Gondra schema language

A schema is a UTF-8 text file. Names start with an ASCII letter and continue with ASCII letters, digits or underscores. Names are case-sensitive. Whitespace and `//` line comments separate tokens. Newlines have no special meaning. Strings use JSON double-quote and escape rules.

```ebnf
schema       = { datasource | generator | enum | model } ;
datasource   = "datasource", name, "{", { setting }, "}" ;
generator    = "generator", name, "{", { name, "=", string }, "}" ;
setting      = "provider", "=", string | "url", "=", "env", "(", string, ")" ;
enum         = "enum", name, "{", name, { name }, "}" ;
model        = "model", name, "{", { field | index | mapping }, "}" ;
index        = ( "@@index" | "@@unique" | "@@id" ), "(", names, [ ",", "where", ":", name ], ")" ;
mapping      = "@@map", "(", string, ")" ;
names        = "[", name, { ",", name }, "]" ;
field        = name, ( scalar | name ), [ "?" | "[]" ], { attribute } ;
scalar       = "String" | "UUID" | "Int" | "BigInt" | "Float" | "Boolean" | "DateTime" | "JSON" | "Decimal" ;
attribute    = "@id" | "@unique" | "@updatedAt" | "@map", "(", string, ")" | "@default", "(", value, ")" | relation ;
relation     = "@relation", "(", ( string, [ ",", keys ] | keys ), ")" ;
keys         = argument, { ",", argument } ;
argument     = local | target | ( "onDelete" | "onUpdate" ), ":", name ;
local        = "fields", ":", names ;
target       = "references", ":", names ;
value        = string | number | name | "true" | "false" | "uuid()" | "now()" ;
number       = [ "-" ], digit, { digit }, [ ".", digit, { digit } ] ;
```

The schema contains at least one model. The optional datasource declares both `provider = "postgresql"` and `url = env("DATABASE_URL")`. The environment variable can have another name. Without a datasource declaration, the generated client uses `DATABASE_URL`. Validation and code generation do not open a database connection.

Every model declares one primary key using a required `@id` field or `@@id([...])`. A `?` field can contain SQL `NULL`. `@unique` creates a unique constraint and identifies a field available for unique lookups. Identifiers map to snake case for PostgreSQL. For example, `APIClient` becomes `api_client` and `createdAt` becomes `created_at`. Collisions within a namespace and names exceeding PostgreSQL’s 63-byte identifier limit produce validation errors.

| Scalar | PostgreSQL type | Defaults |
| --- | --- | --- |
| String | text | JSON string literal, `uuid()` |
| UUID | uuid | `uuid()` |
| Int | integer | Signed 32-bit integer |
| BigInt | bigint | Signed 64-bit integer |
| Float | double precision | Finite number |
| Boolean | boolean | `true` or `false` |
| DateTime | timestamptz | `now()` |
| JSON | jsonb | A string containing valid JSON |
| Decimal | numeric | Exact decimal number |
| An enum | named PostgreSQL enum type | A declared enum label |

Append `[]` to a scalar or enum type for a required PostgreSQL array. For a model type, `[]` declares an inverse relation. Put `@relation(fields: [localColumn], references: [targetColumn])` on the owning singular model field. Local and target columns must match in type. The referenced columns must form a primary or unique key. Optional owning relations require nullable foreign-key columns. A scalar foreign-key field stores the value and the model field names the relationship. A single `@@index([first, second])` declaration creates an ordered composite index; `@@unique([first, second])` enforces uniqueness over the pair.

## Generators, mappings and timestamps

A `generator client { provider = "gondra-client" output = "./db" }` block sets the generated client directory relative to the schema. The CLI accepts an explicit output override. `@map("column name")` and `@@map("table name")` bind a Go-facing field or model to a quoted PostgreSQL identifier. Generated queries, indexes and foreign keys use the physical names. `@updatedAt` applies to a required `DateTime` field. PostgreSQL supplies its creation time through `now()`, and Gondra updates the field during client mutations. Direct SQL writers control their own update timestamps.

## Keys, partial indexes and relationships

Use `@@id([tenantId, number])` to declare an ordered composite primary key. Every component is required. A partial index may name a Boolean column as its predicate, for example `@@index([slug], where: published)`. The same syntax on `@@unique` enforces uniqueness only for rows matching the predicate. A partial unique index cannot serve as a referenced foreign key.

For a one-to-one inverse, declare `profile Profile?` and place a unique foreign key on the owning `Profile` field. To disambiguate multiple links between the same pair of models, write `@relation("Author", fields: [authorId], references: [id])` on the owner and `@relation("Author")` on its inverse. Two matching list fields declare a many-to-many link. The compiler creates a junction table with foreign keys, a composite primary key and a reverse lookup index. Both endpoint models require a single-column primary key for implicit junctions. An explicit model can represent additional columns or composite endpoint keys. Foreign keys are emitted after referenced tables, so valid self-references and cyclic table dependencies can be created in one migration.

An owning foreign key accepts `onDelete` and `onUpdate` actions of `Cascade`, `Restrict`, `NoAction`, `SetNull` or `SetDefault`. `SetNull` requires nullable foreign-key fields. Deleting an endpoint of an implicit many-to-many relationship removes its junction rows.

Validation reports foreign-key cycles as sorted groups of strongly connected models. A self-reference forms a one-model cycle. The CLI JSON result includes `foreign_key_cycles`. Inverse fields and implicit junction proxies do not create foreign keys on the endpoint tables.
