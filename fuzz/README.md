# Coverage-guided schema testing

The `schema` libFuzzer target mutates UTF-8 schemas, tokenizes and parses them with the production frontend, checks repeatable successful validation, traverses the foreign-key graph and emits PostgreSQL DDL. Its checked-in corpus starts with the basic and vision schemas.

Run from the repository root with Rust nightly, a C++ compiler, and `cargo-fuzz` installed. The first corpus directory receives new test cases. The checked-in corpus supplies seeds.

```sh
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz --locked
mkdir -p target/fuzz-corpus/schema
cargo +nightly fuzz run --dev schema target/fuzz-corpus/schema fuzz/corpus/schema -- -runs=256 -max_len=4096
```

For a longer session, replace `-runs=256` with `-max_total_time=3600`. Replay a minimized reproducer with `cargo +nightly fuzz run schema path/to/reproducer`.
