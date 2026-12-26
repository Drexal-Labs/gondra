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

`FindUnique` exposes methods for primary keys, unique fields, and composite unique indexes. `Query().Where(...)` and `FindMany(...)` build the same query. Separate filter arguments combine with AND, `Count(ctx)` counts all matches before pagination, and `First(ctx)` returns `runtime.ErrNotFound` when no rows match. Ordinary queries default to primary-key ordering. For a distinct projection, pass an explicit order on a selected field when the order matters. Query and mutation builders are mutable and belong to a single operation.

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

## Boolean filters, projections, and aggregates

`UserWhere.And`, `Or`, and `Not` combine typed predicates. String fields expose `Contains`, `StartsWith`, and `EndsWith`. These helpers match their arguments literally, including percent signs and underscores. `Like` and `ILike` accept PostgreSQL patterns. `In` and `NotIn` take variadic scalar values. Array fields expose `Contains`, `ContainedBy`, and `Overlaps`. JSONB fields support `Contains` and `HasKey`. A string field's `Search` method uses PostgreSQL's simple text-search dictionary and a parameterized plain-text query.

```go
query := client.User.Query().
    Where(db.UserWhere.Or(
        db.UserWhere.EmailEndsWith("@example.com"),
        db.UserWhere.HasPosts(db.PostWhere.TitleSearch("postgres")),
    )).
    Select(db.UserFields.Email).
    OrderBy(db.UserBy.EmailAsc()).
    Limit(20)
rows, total, err := query.AllWithTotal(ctx)
```

`Select` fetches the requested columns into the corresponding model fields. Other fields retain their Go zero values. `Distinct` deduplicates selected rows before pagination. `AllWithTotal` uses a common table expression and a window function to return a page and its total count from one PostgreSQL snapshot. It returns the count even for an empty page. Use full model rows with eager relationship loading.

`query.SQL()` returns the SQL and bound values separately. `query.Exists(ctx)` checks whether any record matches. `query.Aggregate()` exposes field-specific minimum and maximum methods on supported orderable fields and sum and average methods on numeric fields. Numeric aggregates preserve PostgreSQL numeric precision. A nil aggregate value means no non-null input values matched. The aggregate operates on rows matching the filters before pagination. `query.Count(ctx)` also honors `Distinct`.

Numeric update builders support atomic operations such as `IncrementPoints(1)` and `DecrementPoints(2)`. PostgreSQL applies the arithmetic in the UPDATE statement. A SQL NULL continues to follow SQL arithmetic rules. An `@updatedAt` field takes a database timestamp when the generated client creates or updates a record, unless the caller sets the timestamp explicitly. When a model declares `@@id([team, slug])`, its generated key struct supplies both fields to `Update` and `Delete`. `FindUnique().ByTeamAndSlug` and `Upsert().ByTeamAndSlug` also accept them directly.

## Nested writes and eager loading

In the vision example, a user has several posts and one optional profile. Pass a child create builder to write that record in the same transaction as its parent. The generator supplies the foreign key.

```go
person, err := client.User.Create().
    SetEmail("ada@example.com").
    CreatePosts(client.Post.Create().SetTitle("Getting started")).
    CreateProfile(client.Profile.Create().SetBio("Go developer")).
    Save(ctx)
if err != nil {
    return err
}
_, err = client.User.Update(person.ID).
    UpdatePosts(func(update *db.PostUpdateMany) { update.SetPublished(true) }).
    Save(ctx)
```

`DeletePosts(filters...)` on a user update deletes the matching related posts. A failure in any nested write rolls back the parent and its nested writes. PostgreSQL foreign keys apply throughout. A required owning reference must continue to point to an existing record.

Read related data with `WithPosts()` or `WithProfile()` on a query. Each include runs a batched query for the returned parents. Explicit `LoadPosts` and `LoadProfile` calls can populate existing models later. Related records can also be tested with `UserWhere.HasPosts(...)` and `UserWhere.HasProfile(...)`. For implicit many-to-many relations the generated model client exposes `Link<Relation>` and `Unlink<Relation>` methods taking a parent record followed by target records. The same eager loaders and relation predicates work in either direction.

## Raw PostgreSQL

`client.Raw(sql, args...)` executes parameterized SQL on the current pool or transaction. Use `Scan` for one row, `Exec` for commands, or `Rows` for streaming. A caller receiving `Rows` closes the result set and checks its final error. `runtime.Collect` accepts pgx row mappers for typed multi-row results.

```go
type RankedEmail struct {
    Email    string
    Position int64
}
query := client.Raw(`
    WITH authors AS (SELECT email FROM "user" WHERE email LIKE $1)
    SELECT email, row_number() OVER (ORDER BY email) AS position
    FROM authors ORDER BY position`, "%@example.com")
ranked, err := runtime.Collect(ctx, query, pgx.RowToStructByName[RankedEmail])
```
