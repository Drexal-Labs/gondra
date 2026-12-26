use gondra::schema;
use proptest::prelude::*;

proptest! {
    // Mutate working declarations so most cases reach the parser or semantic
    // analysis beyond the very first token. Keep failing inputs reproducible.
    #[test]
    fn mutated_declarations_have_a_deterministic_result(
        edits in prop::collection::vec((any::<usize>(), 0..12usize, "[{}()@=a-zA-Z0-9?\\[\\] \"/]{0,10}"), 1..8)
    ) {
        let mut source = r#"
            enum Role { MEMBER ADMIN }
            model User { id UUID @id @default(uuid()) email String @unique role Role posts Post[] }
            model Post { id Int @id userId UUID user User @relation(fields: [userId], references: [id]) }
        "#.to_owned();
        // The seed and mutation alphabet are ASCII, so every offset is a UTF-8 boundary.
        for (index, length, replacement) in edits {
            let start = index % (source.len() + 1);
            source.replace_range(start..(start + length).min(source.len()), &replacement);
        }
        prop_assert_eq!(schema::parse(&source), schema::parse(&source));
    }
}
