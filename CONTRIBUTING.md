# Contributing

Use stable Rust, Go 1.25 or newer, and Docker with access to PostgreSQL 17 images. Install the development CLI with `cargo install --locked --path compiler`. Follow [TESTING.md](TESTING.md) before submitting a change.

Change the schema grammar and validation together. Keep model and storage names distinct in generated SQL. When a generated API changes, regenerate the example clients, compile them, and update the client guide. Add a PostgreSQL integration test when the behavior depends on database constraints, types or transaction boundaries.

For migrations, test upgrades from an existing snapshot as well as fresh deployment. Keep applied example migration files immutable. Include the operation, necessary environment, and reproducible command when reporting a bug. Exclude database URLs and application data from reports.
