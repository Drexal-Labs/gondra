package comparison_test

import (
	"context"
	"fmt"
	"strings"
	"testing"

	"entgo.io/ent/dialect"
	entsql "entgo.io/ent/dialect/sql"
	"github.com/Drexal-Labs/gondra/benchmarks/comparison/sqlcblog"
	blog "github.com/Drexal-Labs/gondra/examples/blog/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/google/uuid"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/stdlib"
	"github.com/uptrace/bun"
	"github.com/uptrace/bun/dialect/pgdialect"
	"gorm.io/driver/postgres"
	"gorm.io/gorm"
)

const parentTable = `unnest(?::uuid[]) WITH ORDINALITY AS src(id, ordinal)`
const joinUsers = `JOIN "user" AS u ON u.id=src.id`
const projection = `src.ordinal AS parent, u.id, u.email, u.name, u.role`

// Each row contains one fully hydrated author and the position of its parent Post.
type authorRow struct {
	Parent int
	ID     string
	Email  string
	Name   *string
	Role   string
}

func (r *authorRow) attach(parents []*blog.Post) {
	parents[r.Parent-1].Author = &blog.User{ID: r.ID, Email: r.Email, Name: r.Name, Role: blog.Role(r.Role)}
}

type scannedRows interface {
	Next() bool
	Scan(...any) error
	Err() error
}

func attachRows(rows scannedRows, parents []*blog.Post) error {
	for rows.Next() {
		var r authorRow
		if err := rows.Scan(&r.Parent, &r.ID, &r.Email, &r.Name, &r.Role); err != nil {
			return err
		}
		r.attach(parents)
	}
	return rows.Err()
}

func lookupKeys(parents []*blog.Post) []pgtype.UUID {
	keys := make([]pgtype.UUID, len(parents))
	for i, p := range parents {
		keys[i] = pgtype.UUID{Bytes: uuid.MustParse(p.AuthorID), Valid: true}
	}
	return keys
}
func lookupArray(parents []*blog.Post) string {
	keys := make([]string, len(parents))
	for i, p := range parents {
		keys[i] = p.AuthorID
	}
	return "{" + strings.Join(keys, ",") + "}"
}

func BenchmarkLoadAuthors(b *testing.B) {
	ctx := b.Context()
	_, pool := testdb.Start(b, "../../examples/blog/db/schema.sql")
	if _, err := pool.Exec(ctx, `INSERT INTO "user" (email,name) SELECT 'writer' || n || '@example.com', 'Name' FROM generate_series(1,10000) n; ANALYZE "user"`); err != nil {
		b.Fatal(err)
	}
	rows, err := pool.Query(ctx, `SELECT id FROM "user" ORDER BY id LIMIT 50`)
	if err != nil {
		b.Fatal(err)
	}
	var parents []*blog.Post
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			b.Fatal(err)
		}
		parents = append(parents, &blog.Post{AuthorID: id}, &blog.Post{AuthorID: id})
	}
	rows.Close()
	if rows.Err() != nil || len(parents) != 100 {
		b.Fatal("seed authors", rows.Err())
	}
	sqlDB := stdlib.OpenDBFromPool(pool)
	b.Cleanup(func() { _ = sqlDB.Close() })
	g, err := gorm.Open(postgres.New(postgres.Config{Conn: sqlDB}), &gorm.Config{})
	if err != nil {
		b.Fatal(err)
	}
	bunDB := bun.NewDB(sqlDB, pgdialect.New())
	entDriver := entsql.OpenDB(dialect.Postgres, sqlDB)
	queries := sqlcblog.New(pool)
	client := blog.New(pool)
	paths := []struct {
		name string
		load func(context.Context) error
	}{
		{"gondra", func(ctx context.Context) error { return client.Post.LoadAuthor(ctx, parents...) }},
		{"pgx", func(ctx context.Context) error {
			rows, err := pool.Query(ctx, "SELECT "+projection+" FROM "+strings.Replace(parentTable, "?", "$1", 1)+" "+joinUsers+" ORDER BY src.ordinal", lookupKeys(parents))
			if err != nil {
				return err
			}
			defer rows.Close()
			return attachRows(rows, parents)
		}},
		{"sqlc", func(ctx context.Context) error {
			rows, err := queries.AuthorsByParent(ctx, lookupKeys(parents))
			if err != nil {
				return err
			}
			for _, r := range rows {
				parents[r.Parent-1].Author = &blog.User{ID: uuid.UUID(r.ID.Bytes).String(), Email: r.Email, Name: r.Name, Role: blog.Role(r.Role)}
			}
			return nil
		}},
		{"ent_sql_builder", func(ctx context.Context) error {
			builder := entsql.Dialect(dialect.Postgres)
			u := builder.Table("user").As("u")
			src := builder.Table("src")
			keys := entsql.Expr(strings.Replace(parentTable, "?", "$1", 1), lookupArray(parents))
			s := builder.Select(src.C("ordinal"), u.C("id"), u.C("email"), u.C("name"), u.C("role")).
				FromExpr(keys).Join(u).On(u.C("id"), src.C("id")).OrderBy(src.C("ordinal"))
			stmt, args := s.Query()
			var rows entsql.Rows
			if err := entDriver.Query(ctx, stmt, args, &rows); err != nil {
				return err
			}
			defer rows.Close()
			return attachRows(&rows, parents)
		}},
		{"gorm", func(ctx context.Context) error {
			var rows []authorRow
			err := g.WithContext(ctx).Table(parentTable, lookupArray(parents)).Select(projection).Joins(joinUsers).Order("src.ordinal").Scan(&rows).Error
			for _, r := range rows {
				r.attach(parents)
			}
			return err
		}},
		{"bun", func(ctx context.Context) error {
			var rows []authorRow
			err := bunDB.NewSelect().TableExpr(parentTable, lookupArray(parents)).ColumnExpr(projection).Join(joinUsers).OrderExpr("src.ordinal").Scan(ctx, &rows)
			for _, r := range rows {
				r.attach(parents)
			}
			return err
		}},
	}
	for _, path := range paths {
		b.Run(path.name, func(b *testing.B) {
			for _, p := range parents {
				p.Author = nil
			}
			b.ReportAllocs()
			for b.Loop() {
				if err := path.load(ctx); err != nil {
					b.Fatal(err)
				}
			}
			for i, p := range parents {
				if p.Author == nil || p.Author.ID != p.AuthorID || p.Author.Email == "" || p.Author.Name == nil || string(p.Author.Role) != "MEMBER" {
					b.Fatal(fmt.Errorf("parent %d has invalid author", i))
				}
			}
			b.ReportMetric(100, "parents/op")
			b.ReportMetric(1, "queries/op")
		})
	}
}
