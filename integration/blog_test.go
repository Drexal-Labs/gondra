package integration_test

import (
	"context"
	"encoding/json"
	"errors"
	"testing"

	"github.com/Drexal-Labs/gondra/examples/blog/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/Drexal-Labs/gondra/runtime"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgtype"
)

type queryCounter struct {
	runtime.Executor
	reads int
}

func (counter *queryCounter) Query(ctx context.Context, sql string, args ...any) (pgx.Rows, error) {
	counter.reads++
	return counter.Executor.Query(ctx, sql, args...)
}

func TestBlog(t *testing.T) {
	url, pool := testdb.Start(t, "../examples/blog/db/schema.sql")
	ctx := t.Context()
	client, err := db.Open(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	alice, err := client.User.Create().SetEmail("alice@example.com").Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	bob, err := client.User.Upsert().ByEmail("bob@example.com").SetName("Bob").Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if alice.Role != db.RoleMember {
		t.Fatalf("enum default: %s", alice.Role)
	}
	updated, err := client.User.Upsert().ByEmail(bob.Email).SetName("Robert").Save(ctx)
	if err != nil || updated.ID != bob.ID || updated.Name == nil || *updated.Name != "Robert" {
		t.Fatalf("upsert: %+v %v", updated, err)
	}
	updated, err = client.User.Update(bob.ID).SetRole(db.RoleAdmin).Save(ctx)
	if err != nil || updated.Role != db.RoleAdmin {
		t.Fatalf("update: %+v %v", updated, err)
	}
	page, err := client.User.FindMany().OrderBy(db.UserBy.EmailAsc()).Offset(1).Limit(1).All(ctx)
	if err != nil || len(page) != 1 || page[0].ID != bob.ID {
		t.Fatalf("pagination: %+v %v", page, err)
	}
	first, err := client.User.FindFirst(ctx, db.UserWhere.EmailEQ(bob.Email))
	if err != nil || first.ID != bob.ID {
		t.Fatalf("find first: %+v %v", first, err)
	}
	if n, err := client.User.Count(ctx, db.UserWhere.RoleEQ(db.RoleMember)); err != nil || n != 1 {
		t.Fatalf("count: %d %v", n, err)
	}
	if n, err := client.User.UpdateMany(db.UserWhere.EmailEQ(bob.Email)).SetNameNull().Save(ctx); err != nil || n != 1 {
		t.Fatalf("update many: %d %v", n, err)
	}
	first, err = client.User.FindUnique().ByEmail(ctx, bob.Email)
	if err != nil || first.Name != nil {
		t.Fatalf("clear name: %+v %v", first, err)
	}

	var price pgtype.Numeric
	if err := price.Scan("19.95"); err != nil {
		t.Fatal(err)
	}
	post, err := client.Post.Create().SetTitle("Hello").SetAuthorID(alice.ID).SetTags([]string{"go", "postgres"}).SetMetadata(json.RawMessage(`{"lang":"go"}`)).SetPrice(price).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var metadata map[string]string
	if post.Metadata == nil || json.Unmarshal(*post.Metadata, &metadata) != nil || metadata["lang"] != "go" || len(post.Tags) != 2 || post.Tags[1] != "postgres" || post.Price == nil || !post.Price.Valid || post.Published {
		t.Fatalf("PostgreSQL values: %+v", post)
	}
	second, err := client.Post.Create().SetTitle("Another").SetAuthorID(alice.ID).SetTags([]string{}).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	counted := &queryCounter{Executor: pool}
	loader := db.New(counted)
	if err := loader.User.LoadPosts(ctx, alice, bob); err != nil {
		t.Fatal(err)
	}
	if len(alice.Posts) != 2 || len(bob.Posts) != 0 || counted.reads != 1 {
		t.Fatalf("inverse relation: alice %d, bob %d, reads %d", len(alice.Posts), len(bob.Posts), counted.reads)
	}
	if err := loader.Post.LoadAuthor(ctx, post, second); err != nil {
		t.Fatal(err)
	}
	if post.Author == nil || second.Author == nil || second.Author.ID != alice.ID || post.Author.ID != alice.ID || counted.reads != 2 {
		t.Fatalf("forward relation: %+v, reads %d", post, counted.reads)
	}
	if _, err := client.User.Delete(ctx, alice.ID); !errors.Is(err, runtime.ErrForeignKey) {
		t.Fatalf("expected FK restriction: %v", err)
	}
	if n, err := client.Post.DeleteMany(ctx, db.PostWhere.AuthorIDEQ(alice.ID)); err != nil || n != 2 {
		t.Fatalf("delete many: %d %v", n, err)
	}
	if deleted, err := client.User.Delete(ctx, alice.ID); err != nil || deleted.ID != alice.ID {
		t.Fatalf("delete: %+v %v", deleted, err)
	}

	if err := client.Transaction(ctx, func(tx *db.Client) error {
		_, err := tx.User.Create().SetEmail("committed@example.com").Save(ctx)
		return err
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := client.User.FindUnique().ByEmail(ctx, "committed@example.com"); err != nil {
		t.Fatal(err)
	}
}
