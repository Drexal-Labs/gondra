package benchmarks_test

import (
	"fmt"
	"sync/atomic"
	"testing"

	"github.com/Drexal-Labs/gondra/examples/basic/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/jackc/pgx/v5"
)

const projection = `"id", "email", "name"`

func scanUser(row pgx.Row) (*db.User, error) {
	var u db.User
	err := row.Scan(&u.ID, &u.Email, &u.Name)
	return &u, err
}

func BenchmarkMutations(b *testing.B) {
	_, pool := testdb.Start(b, "../examples/basic/db/schema.sql")
	ctx := b.Context()
	client := db.New(pool)
	type adapter struct {
		name        string
		create      func(string) error
		batch       func([]string) error
		update      func(id, value string) error
		remove      func(string) error
		transaction func(string) error
	}
	paths := []adapter{
		{"gondra", func(email string) error { _, err := client.User.Create().SetEmail(email).Save(ctx); return err },
			func(emails []string) error {
				rows := make([]*db.UserCreate, len(emails))
				for i, email := range emails {
					rows[i] = client.User.Create().SetEmail(email)
				}
				_, err := client.User.CreateMany(ctx, rows...)
				return err
			},
			func(id, value string) error { _, err := client.User.Update(id).SetName(value).Save(ctx); return err },
			func(id string) error { _, err := client.User.Delete(ctx, id); return err },
			func(id string) error {
				return client.Transaction(ctx, func(tx *db.Client) error { _, err := tx.User.FindUnique().ByID(ctx, id); return err })
			}},
		{"pgx", func(email string) error {
			_, err := scanUser(pool.QueryRow(ctx, `INSERT INTO "user" ("email") VALUES ($1) RETURNING `+projection, email))
			return err
		},
			func(emails []string) error {
				var batch pgx.Batch
				for _, email := range emails {
					batch.Queue(`INSERT INTO "user" ("email") VALUES ($1) RETURNING `+projection, email)
				}
				results := pool.SendBatch(ctx, &batch)
				for range emails {
					if _, err := scanUser(results.QueryRow()); err != nil {
						_ = results.Close()
						return err
					}
				}
				return results.Close()
			},
			func(id, value string) error {
				_, err := scanUser(pool.QueryRow(ctx, `UPDATE "user" SET "name" = $1 WHERE "id" = $2 RETURNING `+projection, value, id))
				return err
			},
			func(id string) error {
				_, err := scanUser(pool.QueryRow(ctx, `DELETE FROM "user" WHERE "id" = $1 RETURNING `+projection, id))
				return err
			},
			func(id string) error {
				return pgx.BeginFunc(ctx, pool, func(tx pgx.Tx) error {
					_, err := scanUser(tx.QueryRow(ctx, `SELECT `+projection+` FROM "user" WHERE "id" = $1`, id))
					return err
				})
			}},
	}
	reset := func(b *testing.B, seed int) {
		b.Helper()
		if _, err := pool.Exec(ctx, `TRUNCATE "user"`); err != nil {
			b.Fatal(err)
		}
		if seed > 0 {
			_, err := pool.Exec(ctx, `INSERT INTO "user" (id,email) SELECT ('00000000-0000-0000-0000-' || lpad(n::text,12,'0'))::uuid, 'seed-' || n || '@example.com' FROM generate_series(1, $1::int) AS n`, seed)
			if err != nil {
				b.Fatal(err)
			}
		}
	}
	const firstID = "00000000-0000-0000-0000-000000000001"
	for _, path := range paths {
		b.Run(path.name, func(b *testing.B) {
			b.Run("insert", func(b *testing.B) {
				reset(b, 1000)
				b.ReportAllocs()
				var i int
				for b.Loop() {
					i++
					if err := path.create(fmt.Sprintf("insert-%d@example.com", i)); err != nil {
						b.Fatal(err)
					}
				}
			})
			b.Run("batch_16", func(b *testing.B) {
				reset(b, 1000)
				b.ReportAllocs()
				var n int
				for b.Loop() {
					emails := make([]string, 16)
					for i := range emails {
						emails[i] = fmt.Sprintf("batch-%d@example.com", n)
						n++
					}
					if err := path.batch(emails); err != nil {
						b.Fatal(err)
					}
				}
				b.ReportMetric(float64(16*b.N)/b.Elapsed().Seconds(), "rows/s")
			})
			b.Run("update", func(b *testing.B) {
				reset(b, 1000)
				b.ReportAllocs()
				for b.Loop() {
					if err := path.update(firstID, "updated"); err != nil {
						b.Fatal(err)
					}
				}
			})
			b.Run("delete", func(b *testing.B) {
				reset(b, b.N)
				b.ReportAllocs()
				b.ResetTimer()
				for i := range b.N {
					if err := path.remove(fmt.Sprintf("00000000-0000-0000-0000-%012d", i+1)); err != nil {
						b.Fatal(err)
					}
				}
			})
			b.Run("transaction", func(b *testing.B) {
				reset(b, 1000)
				b.ReportAllocs()
				for b.Loop() {
					if err := path.transaction(firstID); err != nil {
						b.Fatal(err)
					}
				}
			})
			b.Run("concurrent_writes", func(b *testing.B) {
				reset(b, 1000)
				b.ReportAllocs()
				var n atomic.Uint64
				b.ResetTimer()
				b.RunParallel(func(pb *testing.PB) {
					for pb.Next() {
						i := n.Add(1)
						id := fmt.Sprintf("00000000-0000-0000-0000-%012d", 1+i%16)
						if err := path.update(id, "updated"); err != nil {
							b.Error(err)
							return
						}
					}
				})
			})
		})
	}
}
