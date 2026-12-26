# Gondra schema language

A schema is a UTF-8 text file. Names start with an ASCII letter and continue with ASCII letters, digits or underscores. Names are case-sensitive. Whitespace and `//` line comments separate tokens. Newlines have no special meaning. Strings use JSON double-quote and escape rules.

```ebnf
schema       = { datasource | enum | model } ;
datasource   = "datasource", name, "{", { setting }, "}" ;
setting      = "provider", "=", string | "url", "=", "env", "(", string, ")" ;
enum         = "enum", name, "{", name, { name }, "}" ;
model        = "model", name, "{", { field | index }, "}" ;
index        = ( "@@index" | "@@unique" ), "(", names, ")" ;
names        = "[", name, { ",", name }, "]" ;
field        = name, ( scalar | name ), [ "?" | "[]" ], { attribute } ;
scalar       = "String" | "UUID" | "Int" | "BigInt" | "Float" | "Boolean" | "DateTime" | "JSON" | "Decimal" ;
attribute    = "@id" | "@unique" | "@default", "(", value, ")" | relation ;
relation     = "@relation", "(", ( local, ",", target | target, ",", local ), ")" ;
local        = "fields", ":", names ;
target       = "references", ":", names ;
value        = string | number | name | "true" | "false" | "uuid()" | "now()" ;
number       = [ "-" ], digit, { digit }, [ ".", digit, { digit } ] ;
```

The schema contains at least one model. The optional datasource declares both `provider = "postgresql"` and `url = env("DATABASE_URL")`. The environment variable can have another name. Without a datasource declaration, the generated client uses `DATABASE_URL`. Validation and code generation do not open a database connection.

Every model has exactly one required `@id` field. A `?` field can contain SQL `NULL`. `@unique` creates a unique constraint and identifies a field available for unique lookups. Identifiers map to snake case for PostgreSQL. For example, `APIClient` becomes `api_client` and `createdAt` becomes `created_at`. Collisions within a namespace and names exceeding PostgreSQL’s 63-byte identifier limit produce validation errors.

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
