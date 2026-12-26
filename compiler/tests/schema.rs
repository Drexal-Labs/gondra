use gondra::schema::{parse, snake_case};
use proptest::prelude::*;

#[test]
fn parses_datasource_model_and_defaults_into_ir() {
    let input = r#"
      datasource db { url = env("CUSTOM_DB_URL") provider = "postgresql" }
      // Arbitrary whitespace and multiple fields per line are valid.
      model User {
        id UUID @id @default(uuid())  email String @unique
        name String? lastSeen DateTime @default(now())
        nickname String @default("quote: \" and Unicode ☃")
      }
    "#;
    let ir = parse(input).unwrap();
    assert_eq!(ir.datasource_env, "CUSTOM_DB_URL");
    assert_eq!(ir.models[0].name, "User");
    let fields = &ir.models[0].fields;
    assert!(fields[0].id && fields[1].unique && fields[2].nullable);
    assert_eq!(fields[0].default.as_deref(), Some("uuid()"));
    assert_eq!(fields[3].default.as_deref(), Some("now()"));
    assert_eq!(
        fields[4].default.as_deref(),
        Some(r#""quote: \" and Unicode ☃""#)
    );
    assert_eq!(
        serde_json::to_vec(&ir).unwrap(),
        serde_json::to_vec(&parse(input).unwrap()).unwrap()
    );
}

#[test]
fn source_diagnostics_use_character_columns() {
    let error = parse("// ☃\nmodel User {\n  email Strng @id\n}").unwrap_err();
    assert!(error.contains("schema:3:9"), "{error}");
    assert!(error.contains("unknown field type `Strng`"), "{error}");
}

#[test]
fn invalid_schemas_are_rejected_at_the_source() {
    for (schema, expected) in [
        ("", "at least one model"),
        ("model X { id Int }", "exactly one @id"),
        ("model X { id Int? @id }", "must be required"),
        ("model X { id Int @id key String @id }", "exactly one @id"),
        ("model X { id Int @id @id }", "duplicate @id"),
        (
            "model X { id Int @id readAt Int read_at String }",
            "duplicate PostgreSQL identifier",
        ),
        (
            "model X { id Int @id @default(2147483648) }",
            "invalid default",
        ),
        ("model X { id Int @id @default(uuid()) }", "invalid default"),
        (
            "model X { id Int @id data String @default(\"\\u0000\") }",
            "invalid default",
        ),
        ("model X { id Int @id } trailing", "unexpected token"),
        ("model X { id Int @id", "unexpected end"),
        ("model X { id String @id @invalid }", "unknown attribute"),
        ("datasource db { provider = \"sqlite\" }", "postgresql"),
        (
            "datasource db { provider = \"postgresql\" }",
            "requires provider and url",
        ),
        ("datasource db { url = env(\"123\") }", "VARIABLE_NAME"),
    ] {
        let error = parse(schema).expect_err(schema);
        assert!(
            error.contains(expected),
            "{schema}: expected {expected}, got {error}"
        );
    }
}

#[test]
fn generated_sql_name_preserves_word_boundaries() {
    for (name, sql) in [
        ("APIClient", "api_client"),
        ("clientID", "client_id"),
        ("v2Token", "v2_token"),
        ("body", "body"),
    ] {
        assert_eq!(snake_case(name), sql);
    }
}

proptest! {
    #[test]
    fn arbitrary_input_does_not_panic(source in ".{0,128}") {
        let _ = parse(&source);
    }
}

#[test]
fn validated_ir_snapshot() {
    let ir = parse("model Task { id Int @id label String? }").unwrap();
    insta::assert_snapshot!(serde_json::to_string(&ir).unwrap(), @r#"{"datasource_env":"DATABASE_URL","models":[{"name":"Task","fields":[{"name":"id","kind":"Int","nullable":false,"list":false,"id":true,"unique":false,"default":null},{"name":"label","kind":"String","nullable":true,"list":false,"id":false,"unique":false,"default":null}]}]}"#);
}

#[test]
fn compiles_forward_relations_enum_and_composite_index() {
    let schema = parse(
        r#"
        enum Role { MEMBER ADMIN }
        model User { id UUID @id role Role @default(MEMBER) posts Post[] }
        model Post {
            id UUID @id
            authorId UUID
            author User @relation(fields: [authorId], references: [id])
            tags String[]
            metadata JSON?
            price Decimal?
            published Boolean
            @@index([authorId, published])
        }
    "#,
    )
    .unwrap();
    let post = &schema.models[1];
    assert_eq!(post.relations[0].references, ["id"]);
    assert!(schema.models[0].relations[0].list);
    assert!(post.fields.iter().all(|f| f.name != "author"));
    assert_eq!(post.indexes[0].fields, ["authorId", "published"]);
    let ddl = gondra::postgres::ddl(&schema).unwrap();
    for piece in [
        "CREATE TYPE \"role\" AS ENUM (E'MEMBER', E'ADMIN')",
        "\"role\" \"role\" NOT NULL DEFAULT E'MEMBER'",
        "\"tags\" text[]",
        "\"metadata\" jsonb",
        "\"price\" numeric",
        "CREATE INDEX \"post_author_id_published_idx\"",
        "FOREIGN KEY (\"author_id\") REFERENCES \"user\" (\"id\")",
    ] {
        assert!(ddl.contains(piece), "{piece} missing from {ddl}");
    }
    assert!(ddl.find("CREATE TYPE") < ddl.find("CREATE TABLE"));
    assert!(ddl.find("CREATE INDEX") < ddl.find("ALTER TABLE"));
}

#[test]
fn validates_composite_keys_and_relations_across_models() {
    let fixture = "model X { id Int @id a Int b String @@unique([a,b]) } model Y { id Int @id a Int b String owner X @relation(references: [a,b],fields: [a,b]) }";
    let schema = parse(fixture).unwrap();
    assert_eq!(schema.models[1].relations[0].fields, ["a", "b"]);
    for (faulty, expected) in [
        (
            fixture.replace("@@unique", "@@index"),
            "primary or unique key",
        ),
        (
            fixture.replace("fields: [a,b]", "fields: [a,missing]"),
            "does not exist",
        ),
        (
            fixture.replace("fields: [a,b]", "fields: [a,a]"),
            "duplicate relation column",
        ),
        (
            fixture.replace("fields: [a,b]", "fields: [b,a]"),
            "matching scalar types",
        ),
        (
            fixture.replace("fields: [a,b]", "fields: [b]"),
            "same nonzero length",
        ),
        (
            fixture.replace("b String owner", "b String? owner"),
            "nullability",
        ),
        (
            fixture.replace("@@unique([a,b])", "@@unique([missing])"),
            "unknown column",
        ),
        (
            fixture.replace("@@unique([a,b])", "@@unique([a,b]) @@unique([a,b])"),
            "duplicate index",
        ),
    ] {
        let error = parse(&faulty).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn generated_names_fit_postgres_identifier_limit() {
    let field = "a".repeat(60);
    let schema = parse(&format!(
        "model Record {{ id UUID @id {field} Int @@index([{field}]) }}"
    ))
    .unwrap();
    let model = &schema.models[0];
    let name = gondra::postgres::index_name(model, &model.indexes[0]);
    assert_eq!(name.len(), 63);
    assert_eq!(name, gondra::postgres::index_name(model, &model.indexes[0]));
}
