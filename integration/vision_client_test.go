package integration_test

import (
	"errors"
	"github.com/Drexal-Labs/gondra/examples/vision/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/Drexal-Labs/gondra/runtime"
	"github.com/jackc/pgx/v5"
	"strings"
	"testing"
)

func TestVisionClient(t *testing.T) {
	url, _ := testdb.Start(t, "../examples/vision/db/schema.sql")
	ctx := t.Context()
	c, err := db.Open(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	ada, err := c.User.Create().SetEmail("ada%_@example.com").SetName("Ada").
		CreatePosts(c.Post.Create().SetTitle("Gondra basics")).
		CreateProfile(c.Profile.Create().SetBio("Data engineer")).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if ada.UpdatedAt.IsZero() || ada.Profile == nil || len(ada.Posts) != 1 {
		t.Fatalf("nested create or timestamps: %+v", ada)
	}
	by, err := c.Post.Create().SetTitle("Other").CreateAuthor(c.User.Create().SetEmail("other@example.com").SetName("Ada")).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	matching := db.UserWhere.Or(db.UserWhere.EmailContains("%_"), db.UserWhere.And(db.UserWhere.EmailStartsWith("x"), db.UserWhere.EmailEndsWith(".com")))
	if n, err := c.User.Count(ctx, matching); err != nil || n != 1 {
		t.Fatalf("escaped literal/boolean filters: %d %v", n, err)
	}
	if b, err := c.User.Exists(ctx, db.UserWhere.EmailNotIn(ada.Email), db.UserWhere.Not(db.UserWhere.HasProfile())); err != nil || !b {
		t.Fatalf("negated relation exists: %v %v", b, err)
	}
	users, err := c.User.FindMany(db.UserWhere.HasPosts(db.PostWhere.TitleSearch("Gondra"))).WithPosts().WithProfile().All(ctx)
	if err != nil || len(users) != 1 || users[0].Profile == nil || len(users[0].Posts) != 1 {
		t.Fatalf("include and fulltext: %+v %v", users, err)
	}
	projected, err := c.User.Query().Select(db.UserFields.Name).Distinct().All(ctx)
	if err != nil || len(projected) != 1 || projected[0].ID != "" || *projected[0].Name != "Ada" {
		t.Fatalf("distinct projection: %+v %v", projected, err)
	}
	page, total, err := c.User.Query().Select(db.UserFields.Email).OrderBy(db.UserBy.EmailDesc()).Limit(1).AllWithTotal(ctx)
	if err != nil || total != 2 || len(page) != 1 || page[0].Email != "other@example.com" {
		t.Fatalf("window page: %+v %d %v", page, total, err)
	}
	empty, total, err := c.User.Query().Offset(9).AllWithTotal(ctx)
	if err != nil || total != 2 || len(empty) != 0 {
		t.Fatalf("empty window page: %+v %d %v", empty, total, err)
	}
	distinct, err := c.User.Query().Select(db.UserFields.Name).Distinct().Count(ctx)
	if err != nil || distinct != 1 {
		t.Fatalf("distinct count: %d %v", distinct, err)
	}
	sql, args, err := c.User.Query().Where(db.UserWhere.EmailEQ(ada.Email)).SQL()
	if err != nil || len(args) != 1 || args[0] != ada.Email || !strings.Contains(sql, "$1") {
		t.Fatalf("inspect: %s %v %v", sql, args, err)
	}
	oldTime := ada.UpdatedAt
	ada, err = c.User.Update(ada.ID).SetName("Ada B").UpdatePosts(func(p *db.PostUpdateMany) { p.SetPublished(true) }).Save(ctx)
	if err != nil || !ada.UpdatedAt.After(oldTime) {
		t.Fatalf("updatedAt: %+v %v", ada, err)
	}
	if n, err := c.Post.Count(ctx, db.PostWhere.PublishedEQ(true)); err != nil || n != 1 {
		t.Fatalf("nested update: %d %v", n, err)
	}
	_, err = c.User.Update(ada.ID).DeletePosts().Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if n, err := c.Post.Count(ctx); err != nil || n != 1 {
		t.Fatalf("scoped nested delete: %d %v", n, err)
	}
	if _, err := c.Post.FindUnique().ByID(ctx, by.ID); err != nil {
		t.Fatal(err)
	}
	_, err = c.User.Create().SetEmail("rollback@example.com").CreatePosts(c.Post.Create()).Save(ctx)
	if err == nil {
		t.Fatal("invalid nested statement succeeded")
	}
	if _, err = c.User.FindUnique().ByEmail(ctx, "rollback@example.com"); !errors.Is(err, runtime.ErrNotFound) {
		t.Fatalf("nested rollback: %v", err)
	}

	query := c.Raw(`WITH authors AS (SELECT email FROM "user") SELECT email, row_number() OVER (ORDER BY email) AS position FROM authors WHERE email <> $1 ORDER BY position`, "missing")
	type ranked struct {
		Email    string
		Position int64
	}
	ranks, err := runtime.Collect(ctx, query, pgx.RowToStructByName[ranked])
	if err != nil || len(ranks) != 2 || ranks[1].Position != 2 {
		t.Fatalf("raw typed CTE/window: %+v %v", ranks, err)
	}
	var value int
	if err = c.Raw("SELECT $1::integer", 42).Scan(ctx, &value); err != nil || value != 42 {
		t.Fatalf("raw scan: %d %v", value, err)
	}
	if tag, err := c.Raw(`UPDATE "user" SET name = $1 WHERE id = $2`, "Ada", ada.ID).Exec(ctx); err != nil || tag.RowsAffected() != 1 {
		t.Fatalf("raw exec: %v %v", tag, err)
	}
}
