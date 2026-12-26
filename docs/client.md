# Using the generated Go client

Run `gondra generate --schema examples/blog/schema.gondra` to generate the blog client. Apply its schema or migrations to PostgreSQL before opening the client. The examples below use the generated package as `db`.

## Connections and transactions

`db.Open(ctx)` opens a pgxpool using the environment variable declared in the schema. Pass a connection URL to `db.Open(ctx, url)` to override it. Close a client opened this way with `defer client.Close()`. With an existing pgx executor, `db.New(poolOrTx)` leaves the executor under the caller's ownership. For custom PostgreSQL enum arrays, configure all connections in an existing pool to load the relevant enum and array types, as the generated `Open` does.

```go
err := client.Transaction(ctx, func(tx *db.Client) error {
    author, err := tx.User.Create().SetEmail("ada@example.com").Save(ctx)
    if err != nil {
        return err
    }
    _, err = tx.Post.Create().
        SetTitle("Hello").
        SetAuthorID(author.ID).
        SetTags([]string{"intro"}).
        Save(ctx)
    return err
})
```

A successful callback commits. Returning an error or panicking rolls back. Nested transactions use pgx savepoints.

## Writing records

Create builders distinguish omitted fields, explicit zero values, and SQL NULL. An omitted field with a default takes the PostgreSQL default. Use a nullable setter such as `SetNameNull()` to explicitly store NULL. Updates include only supplied fields.

```go
created, err := client.User.Create().SetEmail("lin@example.com").Save(ctx)
updated, err := client.User.Update(created.ID).SetName("Lin").Save(ctx)
count, err := client.User.UpdateMany(db.UserWhere.NameIsNull()).SetName("Guest").Save(ctx)
saved, err := client.User.Upsert().ByEmail("pat@example.com").SetName("Pat").Save(ctx)
removed, err := client.User.Delete(ctx, updated.ID)
count, err = client.User.DeleteMany(ctx, db.UserWhere.EmailEQ("pat@example.com"))
```

Use `client.User.CreateMany(ctx, builders...)` to send create builders in a pgx batch. It returns generated records in input order and rolls back the batch on a database error.

Upsert inserts the supplied values or updates them on a unique-key conflict. An upsert must supply the required create fields. An empty filter list on `UpdateMany` or `DeleteMany` selects every record. Use `errors.Is(err, runtime.ErrUnique)`, `runtime.ErrForeignKey`, and `runtime.ErrNotFound` for classified errors. The underlying pgx error is available through `errors.As`.

## Reading and loading relations

```go
author, err := client.User.FindUnique().ByEmail(ctx, "ada@example.com")
first, err := client.User.FindFirst(ctx, db.UserWhere.NameIsNotNull())
users, err := client.User.FindMany(db.UserWhere.RoleEQ(db.RoleMember)).
    OrderBy(db.UserBy.EmailAsc()).
    Offset(0).Limit(20).All(ctx)
if err != nil {
    return err
}
if err := client.User.LoadPosts(ctx, users...); err != nil {
    return err
}
for _, user := range users {
    fmt.Println(user.Email, len(user.Posts))
}
```

`FindUnique` exposes methods for primary keys, unique fields, and composite unique indexes. `Query().Where(...)` and `FindMany(...)` build the same query. Filters combine with AND, `Count(ctx)` counts all matches before pagination, and `First(ctx)` returns `runtime.ErrNotFound` when no rows match. Without explicit ordering, queries order by primary key. Query and mutation builders are mutable and belong to a single operation.

`LoadPosts` populates the supplied users' posts. `client.Post.LoadAuthor(ctx, posts...)` loads the opposite direction. Each loader joins all supplied parents' keys in one query, splitting large batches at PostgreSQL's bind-parameter limit. A loaded list with no related rows is empty.

## Go field types

| Schema type | Generated Go type |
| --- | --- |
| String, UUID | string |
| Int, BigInt | int32, int64 |
| Boolean, Float | bool, float64 |
| DateTime | time.Time |
| Decimal | pgtype.Numeric |
| JSON | json.RawMessage |
| Enum | Named string type and constants |
| Scalar or enum array | Slice of the element type |
| Nullable field | Pointer to the underlying type |
