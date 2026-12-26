package benchmarks_test

import (
	"encoding/json"
	"testing"

	"github.com/Drexal-Labs/gondra/examples/blog/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/Drexal-Labs/gondra/runtime"
)

func BenchmarkRelationships(b *testing.B) {
	_, pool := testdb.Start(b, "../examples/blog/db/schema.sql")
	ctx := b.Context()
	client := db.New(pool)
	if _, err := pool.Exec(ctx, `INSERT INTO "user" (email) SELECT 'user' || n || '@example.com' FROM generate_series(1,16) AS n`); err != nil {
		b.Fatal(err)
	}
	if _, err := pool.Exec(ctx, `INSERT INTO post (title, author_id, tags) SELECT 'post ' || n, id, ARRAY['go'] FROM "user" CROSS JOIN generate_series(1,4) AS n`); err != nil {
		b.Fatal(err)
	}
	users, err := client.User.FindMany().OrderBy(db.UserBy.IDAsc()).All(ctx)
	if err != nil {
		b.Fatal(err)
	}
	posts, err := client.Post.FindMany().OrderBy(db.PostBy.IDAsc()).All(ctx)
	if err != nil {
		b.Fatal(err)
	}
	loadPosts := func() error {
		keys := make([]string, len(users))
		groups := make([][]*db.Post, len(users))
		for i, user := range users {
			keys[i] = user.ID
		}
		rows, err := pool.Query(ctx, `SELECT p.id,p.title,p.author_id,p.tags,p.metadata,p.price,p.published,parents.pos FROM post AS p JOIN unnest($1::text[]) WITH ORDINALITY AS parents(key,pos) ON p.author_id=parents.key::uuid ORDER BY parents.pos,p.id`, keys)
		if err != nil {
			return err
		}
		defer rows.Close()
		for rows.Next() {
			var p db.Post
			var pos int
			if err := rows.Scan(&p.ID, &p.Title, &p.AuthorID, &p.Tags, &p.Metadata, &p.Price, &p.Published, &pos); err != nil {
				return err
			}
			groups[pos-1] = append(groups[pos-1], &p)
		}
		if err := rows.Err(); err != nil {
			return err
		}
		for i, user := range users {
			user.Posts = groups[i]
		}
		return nil
	}
	loadAuthors := func() error {
		keys := make([]string, len(posts))
		authors := make([]*db.User, len(posts))
		for i, p := range posts {
			keys[i] = p.AuthorID
		}
		rows, err := pool.Query(ctx, `SELECT u.id,u.email,u.name,u.role,parents.pos FROM "user" AS u JOIN unnest($1::text[]) WITH ORDINALITY AS parents(key,pos) ON u.id=parents.key::uuid ORDER BY parents.pos,u.id`, keys)
		if err != nil {
			return err
		}
		defer rows.Close()
		for rows.Next() {
			var u db.User
			var pos int
			if err := rows.Scan(&u.ID, &u.Email, &u.Name, &u.Role, &pos); err != nil {
				return err
			}
			authors[pos-1] = &u
		}
		if err := rows.Err(); err != nil {
			return err
		}
		for i, p := range posts {
			p.Author = authors[i]
		}
		return nil
	}
	for _, test := range []struct {
		name string
		load func() error
	}{
		{"gondra/load_posts", func() error { return client.User.LoadPosts(ctx, users...) }}, {"pgx/load_posts", loadPosts},
		{"gondra/join_authors", func() error { return client.Post.LoadAuthor(ctx, posts...) }}, {"pgx/join_authors", loadAuthors},
	} {
		b.Run(test.name, func(b *testing.B) {
			b.ReportAllocs()
			for b.Loop() {
				if err := test.load(); err != nil {
					b.Fatal(err)
				}
			}
		})
	}
}

// The three measurements isolate SQL construction, server execution, and an
// application request. Server timing excludes transfer and Go-side decoding.
func BenchmarkLookupCost(b *testing.B) {
	b.Run("client_build_only", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			_, _, err := runtime.Select(`"user"`, `"id", "email", "name"`, runtime.Query{Predicates: []runtime.Predicate{{Column: `"email"`, Op: "=", Value: "user5000@example.com"}}})
			if err != nil {
				b.Fatal(err)
			}
		}
	})
	b.Run("server_execution", func(b *testing.B) {
		_, pool := testdb.Start(b, "../examples/basic/db/schema.sql")
		ctx := b.Context()
		_, err := pool.Exec(ctx, `INSERT INTO "user" (email) SELECT 'user' || n || '@example.com' FROM generate_series(1,10000) AS n`)
		if err != nil {
			b.Fatal(err)
		}
		if _, err := pool.Exec(ctx, `ANALYZE "user"`); err != nil {
			b.Fatal(err)
		}
		var total float64
		for b.Loop() {
			var plans []struct {
				ExecMS float64 `json:"Execution Time"`
			}
			var raw []byte
			err := pool.QueryRow(ctx, `EXPLAIN (ANALYZE, TIMING OFF, FORMAT JSON) SELECT id,email,name FROM "user" WHERE email=$1`, "user5000@example.com").Scan(&raw)
			if err != nil {
				b.Fatal(err)
			}
			if err := json.Unmarshal(raw, &plans); err != nil || len(plans) != 1 {
				b.Fatalf("read PostgreSQL plan: %s (%v)", raw, err)
			}
			total += plans[0].ExecMS
		}
		b.ReportMetric(total/float64(b.N), "server-ms/op")
	})
}
