use gondra::{postgres, schema};

#[test]
fn vision_example_compiles_client_metadata_and_one_to_one_relation() {
    let schema=schema::parse(r#"
        generator client { provider = "gondra-client" output = "./db" }
        model User { id String @id @default(uuid()) updatedAt DateTime @updatedAt profile Profile? posts Post[] }
        model Profile { id String @id userId String @unique user User @relation(fields:[userId],references:[id]) }
        model Post { id String @id authorId String author User @relation(fields:[authorId],references:[id]) }
    "#).unwrap();
    assert_eq!(schema.generator_output.as_deref(), Some("./db"));
    let user = &schema.models[0];
    let stamp = user.fields.iter().find(|f| f.updated_at).unwrap();
    assert_eq!(stamp.default.as_deref(), Some("now()"));
    let profile = user.relations.iter().find(|r| r.name == "profile").unwrap();
    assert!(profile.fields.is_empty() && profile.nullable && !profile.list);
    assert_eq!(
        postgres::ddl(&schema)
            .unwrap()
            .matches("FOREIGN KEY")
            .count(),
        2
    );
}

#[test]
fn maps_composite_keys_and_partial_index_to_physical_names() {
    let source = r#"model Book { authorId Int @map("Author ID") number Int enabled Boolean ref Book @relation(fields:[authorId,number],references:[authorId,number]) @@id([authorId,number]) @@index([number],where:enabled) @@map("Books Archive") }"#;
    let ir = schema::parse(source).unwrap();
    let model = &ir.models[0];
    assert_eq!(
        model
            .primary_fields()
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["authorId", "number"]
    );
    let ddl = postgres::ddl(&ir).unwrap();
    for chunk in [
        "CREATE TABLE \"Books Archive\"",
        "PRIMARY KEY (\"Author ID\", \"number\")",
        "WHERE \"enabled\"",
        "REFERENCES \"Books Archive\" (\"Author ID\", \"number\")",
    ] {
        assert!(ddl.contains(chunk), "{ddl}");
    }
}

#[test]
fn implicit_junctions_are_deterministic_including_self_relations() {
    let source = r#"model Group { id Int @id members Person[] } model Person { id Int @id groups Group[] follows Person[] @relation("Follows") followers Person[] @relation("Follows") }"#;
    let ir = schema::parse(source).unwrap();
    let g = ir.models[0].relations[0].join.as_ref().unwrap();
    let p = ir.models[1].relations[0].join.as_ref().unwrap();
    assert_eq!(g.table, p.table);
    assert_ne!(g.local_column, p.local_column);
    assert_eq!(
        postgres::ddl(&ir)
            .unwrap()
            .matches("PRIMARY KEY (a, b)")
            .count(),
        2
    );
}

#[test]
fn rejects_ambiguous_shapes_before_sql_generation() {
    for src in [
        "model X { id Int @id a Int @updatedAt }",
        r#"model X { id Int @id one String @map("same") two String @map("same") }"#,
        r#"model X { id Int @id a Int @@index([id],where:a) }"#,
        r#"model X { a Int b Int? @@id([a,b]) }"#,
        r#"model X { id Int @id child Y? } model Y { id Int @id x Int parent X @relation(fields:[x],references:[id]) }"#,
    ] {
        assert!(schema::parse(src).is_err(), "{src}");
    }
}

#[test]
fn reports_sorted_fk_cycles_and_permits_deferred_ddl() {
    let source="model Zebra { id Int @id a Int edge Amber @relation(fields:[a],references:[id]) } model SelfNode { id Int @id p Int? parent SelfNode? @relation(fields:[p],references:[id]) } model Standalone { id Int @id } model Amber { id Int @id z Int edge Zebra @relation(fields:[z],references:[id]) }";
    let ir = schema::parse(source).unwrap();
    assert_eq!(
        ir.foreign_key_cycles(),
        vec![vec!["Amber", "Zebra"], vec!["SelfNode"]]
    );
    let ddl = postgres::ddl(&ir).unwrap();
    assert!(ddl.rfind("CREATE TABLE").unwrap() < ddl.find("ALTER TABLE").unwrap());
}
