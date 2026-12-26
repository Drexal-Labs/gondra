package comparison_test

import (
	"context"
	"fmt"
	"testing"

	"entgo.io/ent/dialect"
	entsql "entgo.io/ent/dialect/sql"
	"github.com/Drexal-Labs/gondra/benchmarks/comparison/ent"
	"github.com/Drexal-Labs/gondra/benchmarks/comparison/ent/user"
	"github.com/Drexal-Labs/gondra/benchmarks/comparison/sqlc"
	"github.com/Drexal-Labs/gondra/examples/basic/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/google/uuid"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/stdlib"
	"github.com/uptrace/bun"
	"github.com/uptrace/bun/dialect/pgdialect"
	"gorm.io/driver/postgres"
	"gorm.io/gorm"
)

type record struct {
	bun.BaseModel `bun:"table:user,alias:u" gorm:"-"`
	ID            string `bun:"id,pk"`
	Email         string
	Name          *string
}

type implementation struct {
	name string
	byID func(context.Context) error
	page func(context.Context) (int, error)
}

func BenchmarkPostgres(b *testing.B) {
	ctx := b.Context()
	_, pool := testdb.Start(b, "../../examples/basic/db/schema.sql")
	_, err := pool.Exec(ctx, `INSERT INTO "user" (email,name) SELECT 'user' || n || '@example.com', 'Name' FROM generate_series(1, 10000) AS n`)
	if err != nil {
		b.Fatal(err)
	}
	if _, err := pool.Exec(ctx, `ANALYZE "user"`); err != nil {
		b.Fatal(err)
	}
	var key string
	if err := pool.QueryRow(ctx, `SELECT id FROM "user" WHERE email = 'user5000@example.com'`).Scan(&key); err != nil {
		b.Fatal(err)
	}
	id, err := uuid.Parse(key)
	if err != nil {
		b.Fatal(err)
	}
	sqlDB := stdlib.OpenDBFromPool(pool)
	b.Cleanup(func() { _ = sqlDB.Close() })
	gondra := db.New(pool)
	queries := sqlc.New(pool)
	entity := ent.NewClient(ent.Driver(entsql.OpenDB(dialect.Postgres, sqlDB)))
	g, err := gorm.Open(postgres.New(postgres.Config{Conn: sqlDB}), &gorm.Config{})
	if err != nil {
		b.Fatal(err)
	}
	bunDB := bun.NewDB(sqlDB, pgdialect.New())
	paths := []implementation{
		{"gondra", func(ctx context.Context) error { _, err := gondra.User.FindUnique().ByID(ctx, key); return err }, func(ctx context.Context) (int, error) {
			rows, err := gondra.User.FindMany().OrderBy(db.UserBy.IDAsc()).Limit(100).All(ctx)
			return len(rows), err
		}},
		{"pgx", func(ctx context.Context) error {
			var r record
			return pool.QueryRow(ctx, `SELECT "id", "email", "name" FROM "user" WHERE "id" = $1`, key).Scan(&r.ID, &r.Email, &r.Name)
		}, func(ctx context.Context) (int, error) {
			rows, err := pool.Query(ctx, `SELECT "id", "email", "name" FROM "user" ORDER BY id LIMIT 100`)
			if err != nil {
				return 0, err
			}
			defer rows.Close()
			var page []record
			for rows.Next() {
				var r record
				if err := rows.Scan(&r.ID, &r.Email, &r.Name); err != nil {
					return 0, err
				}
				page = append(page, r)
			}
			return len(page), rows.Err()
		}},
		{"sqlc", func(ctx context.Context) error {
			_, err := queries.FindByID(ctx, pgtype.UUID{Bytes: id, Valid: true})
			return err
		}, func(ctx context.Context) (int, error) { rows, err := queries.FindPage(ctx); return len(rows), err }},
		{"ent", func(ctx context.Context) error { _, err := entity.User.Get(ctx, id); return err }, func(ctx context.Context) (int, error) {
			rows, err := entity.User.Query().Order(ent.Asc(user.FieldID)).Limit(100).All(ctx)
			return len(rows), err
		}},
		{"gorm", func(ctx context.Context) error {
			var r record
			return g.WithContext(ctx).Table("user").Where("id = ?", key).Take(&r).Error
		}, func(ctx context.Context) (int, error) {
			var rows []record
			err := g.WithContext(ctx).Table("user").Order("id").Limit(100).Find(&rows).Error
			return len(rows), err
		}},
		{"bun", func(ctx context.Context) error {
			var r record
			return bunDB.NewSelect().Model(&r).Where("id = ?", key).Scan(ctx)
		}, func(ctx context.Context) (int, error) {
			var rows []record
			err := bunDB.NewSelect().Model(&rows).OrderExpr("id ASC").Limit(100).Scan(ctx)
			return len(rows), err
		}},
	}
	for _, path := range paths {
		b.Run(path.name, func(b *testing.B) {
			if err := path.byID(ctx); err != nil {
				b.Fatal(err)
			}
			b.Run("find_by_id", func(b *testing.B) {
				b.ReportAllocs()
				for b.Loop() {
					if err := path.byID(ctx); err != nil {
						b.Fatal(err)
					}
				}
			})
			b.Run("page_100", func(b *testing.B) {
				b.ReportAllocs()
				for b.Loop() {
					n, err := path.page(ctx)
					if err != nil || n != 100 {
						b.Fatal(fmt.Errorf("page: %d rows, err %v", n, err))
					}
				}
			})
			b.Run("concurrent_find_by_id", func(b *testing.B) {
				b.ReportAllocs()
				b.RunParallel(func(pb *testing.PB) {
					for pb.Next() {
						if err := path.byID(ctx); err != nil {
							b.Error(err)
							return
						}
					}
				})
			})
		})
	}
}
