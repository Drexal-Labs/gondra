package comparison_test

import (
	"context"
	"database/sql"
	"encoding/binary"
	"fmt"
	"strconv"
	"testing"

	"entgo.io/ent/dialect"
	entsql "entgo.io/ent/dialect/sql"
	"github.com/Drexal-Labs/gondra/benchmarks/comparison/ent"
	"github.com/Drexal-Labs/gondra/benchmarks/comparison/ent/user"
	"github.com/Drexal-Labs/gondra/benchmarks/comparison/sqlc"
	"github.com/Drexal-Labs/gondra/examples/basic/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/google/uuid"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/jackc/pgx/v5/stdlib"
	"github.com/uptrace/bun"
	"github.com/uptrace/bun/dialect/pgdialect"
	"gorm.io/driver/postgres"
	"gorm.io/gorm"
	"gorm.io/gorm/clause"
)

type input struct {
	id     uuid.UUID
	pgID   pgtype.UUID
	record record
}

func data(n uint64) input {
	var id uuid.UUID
	binary.BigEndian.PutUint64(id[8:], n)
	name := "Name"
	return input{id, pgtype.UUID{Bytes: id, Valid: true}, record{ID: id.String(), Email: "write" + strconv.FormatUint(n, 10) + "@example.com", Name: &name}}
}

type writes struct {
	name   string
	insert func(input) error
	batch  func([]input) (int, error)
	update func(input) error
	delete func(input) error
	txRead func(input) error
}

func gondraWrites(ctx context.Context, pool *pgxpool.Pool) writes {
	client := db.New(pool)
	create := func(r input) *db.UserCreate {
		return client.User.Create().SetID(r.record.ID).SetEmail(r.record.Email).SetName(*r.record.Name)
	}
	return writes{"gondra",
		func(r input) error { _, err := create(r).Save(ctx); return err },
		func(rows []input) (int, error) {
			batch := make([]*db.UserCreate, len(rows))
			for i, r := range rows {
				batch[i] = create(r)
			}
			saved, err := client.User.CreateMany(ctx, batch...)
			return len(saved), err
		},
		func(r input) error {
			_, err := client.User.Update(r.record.ID).SetName("Updated").Save(ctx)
			return err
		},
		func(r input) error { _, err := client.User.DeleteMany(ctx, db.UserWhere.IDEQ(r.record.ID)); return err },
		func(r input) error {
			return client.Transaction(ctx, func(tx *db.Client) error { _, err := tx.User.FindUnique().ByID(ctx, r.record.ID); return err })
		},
	}
}

const insertSQL = `INSERT INTO "user" (id,email,name) VALUES ($1,$2,$3) RETURNING id,email,name`
const fieldsSQL = `SELECT id,email,name FROM "user" WHERE id=$1`

func scanRecord(row pgx.Row) error { var r record; return row.Scan(&r.ID, &r.Email, &r.Name) }

func pgxWrites(ctx context.Context, pool *pgxpool.Pool) writes {
	return writes{"pgx",
		func(r input) error {
			return scanRecord(pool.QueryRow(ctx, insertSQL, r.id, r.record.Email, r.record.Name))
		},
		func(rows []input) (int, error) {
			var batch pgx.Batch
			for _, r := range rows {
				batch.Queue(insertSQL, r.id, r.record.Email, r.record.Name)
			}
			results := pool.SendBatch(ctx, &batch)
			for i := range rows {
				if err := scanRecord(results.QueryRow()); err != nil {
					_ = results.Close()
					return i, err
				}
			}
			return len(rows), results.Close()
		},
		func(r input) error {
			return scanRecord(pool.QueryRow(ctx, `UPDATE "user" SET name=$2 WHERE id=$1 RETURNING id,email,name`, r.id, "Updated"))
		},
		func(r input) error { _, err := pool.Exec(ctx, `DELETE FROM "user" WHERE id=$1`, r.id); return err },
		func(r input) error {
			return pgx.BeginFunc(ctx, pool, func(tx pgx.Tx) error { return scanRecord(tx.QueryRow(ctx, fieldsSQL, r.id)) })
		},
	}
}

func sqlcWrites(ctx context.Context, pool *pgxpool.Pool) writes {
	queries := sqlc.New(pool)
	return writes{"sqlc",
		func(r input) error {
			_, err := queries.InsertUser(ctx, sqlc.InsertUserParams{ID: r.pgID, Email: r.record.Email, Name: r.record.Name})
			return err
		},
		func(rows []input) (int, error) {
			batch := sqlc.InsertUsersParams{Ids: make([]pgtype.UUID, len(rows)), Emails: make([]string, len(rows)), Names: make([]string, len(rows))}
			for i, r := range rows {
				batch.Ids[i] = r.pgID
				batch.Emails[i] = r.record.Email
				batch.Names[i] = *r.record.Name
			}
			saved, err := queries.InsertUsers(ctx, batch)
			return len(saved), err
		},
		func(r input) error {
			name := "Updated"
			_, err := queries.UpdateUser(ctx, sqlc.UpdateUserParams{ID: r.pgID, Name: &name})
			return err
		},
		func(r input) error { _, err := queries.DeleteUser(ctx, r.pgID); return err },
		func(r input) error {
			return pgx.BeginFunc(ctx, pool, func(tx pgx.Tx) error { _, err := queries.WithTx(tx).FindByID(ctx, r.pgID); return err })
		},
	}
}

func entWrites(ctx context.Context, sqlDB *sql.DB) writes {
	client := ent.NewClient(ent.Driver(entsql.OpenDB(dialect.Postgres, sqlDB)))
	create := func(r input) *ent.UserCreate {
		return client.User.Create().SetID(r.id).SetEmail(r.record.Email).SetName(*r.record.Name)
	}
	return writes{"ent",
		func(r input) error { _, err := create(r).Save(ctx); return err },
		func(rows []input) (int, error) {
			builders := make([]*ent.UserCreate, len(rows))
			for i, r := range rows {
				builders[i] = create(r)
			}
			saved, err := client.User.CreateBulk(builders...).Save(ctx)
			return len(saved), err
		},
		func(r input) error { _, err := client.User.UpdateOneID(r.id).SetName("Updated").Save(ctx); return err },
		func(r input) error { _, err := client.User.Delete().Where(user.IDEQ(r.id)).Exec(ctx); return err },
		func(r input) error {
			tx, err := client.Tx(ctx)
			if err != nil {
				return err
			}
			if _, err = tx.User.Get(ctx, r.id); err != nil {
				_ = tx.Rollback()
				return err
			}
			return tx.Commit()
		},
	}
}

func gormWrites(ctx context.Context, sqlDB *sql.DB) (writes, error) {
	g, err := gorm.Open(postgres.New(postgres.Config{Conn: sqlDB}), &gorm.Config{SkipDefaultTransaction: true})
	if err != nil {
		return writes{}, err
	}
	g = g.WithContext(ctx)
	return writes{"gorm",
		func(r input) error { return g.Table("user").Clauses(clause.Returning{}).Create(&r.record).Error },
		func(rows []input) (int, error) {
			batch := make([]record, len(rows))
			for i, r := range rows {
				batch[i] = r.record
			}
			res := g.Table("user").Clauses(clause.Returning{}).Create(&batch)
			return int(res.RowsAffected), res.Error
		},
		func(r input) error {
			var out record
			return g.Model(&out).Table("user").Where("id = ?", r.record.ID).Clauses(clause.Returning{}).Update("name", "Updated").Error
		},
		func(r input) error { return g.Table("user").Where("id = ?", r.record.ID).Delete(&record{}).Error },
		func(r input) error {
			return g.Transaction(func(tx *gorm.DB) error {
				var out record
				return tx.Table("user").Where("id = ?", r.record.ID).Take(&out).Error
			})
		},
	}, nil
}

func bunWrites(ctx context.Context, sqlDB *sql.DB) writes {
	client := bun.NewDB(sqlDB, pgdialect.New())
	return writes{"bun",
		func(r input) error {
			_, err := client.NewInsert().Model(&r.record).Returning("*").Exec(ctx)
			return err
		},
		func(rows []input) (int, error) {
			batch := make([]record, len(rows))
			for i, r := range rows {
				batch[i] = r.record
			}
			res, err := client.NewInsert().Model(&batch).Returning("*").Exec(ctx)
			if err != nil {
				return 0, err
			}
			n, err := res.RowsAffected()
			return int(n), err
		},
		func(r input) error {
			var out record
			_, err := client.NewUpdate().Model(&out).Set("name = ?", "Updated").Where("id = ?", r.record.ID).Returning("*").Exec(ctx)
			return err
		},
		func(r input) error {
			_, err := client.NewDelete().Model((*record)(nil)).Where("id = ?", r.record.ID).Exec(ctx)
			return err
		},
		func(r input) error {
			return client.RunInTx(ctx, nil, func(ctx context.Context, tx bun.Tx) error {
				var out record
				return tx.NewSelect().Model(&out).Where("id = ?", r.record.ID).Scan(ctx)
			})
		},
	}
}

func BenchmarkWrites(b *testing.B) {
	ctx := b.Context()
	_, pool := testdb.Start(b, "../../examples/basic/db/schema.sql")
	sqlDB := stdlib.OpenDBFromPool(pool)
	b.Cleanup(func() { _ = sqlDB.Close() })
	g, err := gormWrites(ctx, sqlDB)
	if err != nil {
		b.Fatal(err)
	}
	seed := data(0)
	setup := func(b *testing.B) {
		if _, err := pool.Exec(ctx, `TRUNCATE "user"`); err != nil {
			b.Fatal(err)
		}
		if _, err := pool.Exec(ctx, `INSERT INTO "user" (email,name) SELECT 'seed'||n||'@example.com', 'Name' FROM generate_series(1,10000) n`); err != nil {
			b.Fatal(err)
		}
		if err := scanRecord(pool.QueryRow(ctx, insertSQL, seed.id, seed.record.Email, seed.record.Name)); err != nil {
			b.Fatal(err)
		}
		if _, err := pool.Exec(ctx, `ANALYZE "user"`); err != nil {
			b.Fatal(err)
		}
		b.ReportAllocs()
	}
	for _, path := range []writes{gondraWrites(ctx, pool), pgxWrites(ctx, pool), sqlcWrites(ctx, pool), entWrites(ctx, sqlDB), g, bunWrites(ctx, sqlDB)} {
		b.Run(path.name, func(b *testing.B) {
			b.Run("insert", func(b *testing.B) {
				setup(b)
				var n uint64
				for b.Loop() {
					n++
					if err := path.insert(data(n)); err != nil {
						b.Fatal(err)
					}
				}
			})
			b.Run("insert_32", func(b *testing.B) {
				setup(b)
				var n uint64
				batch := make([]input, 32)
				for b.Loop() {
					for i := range batch {
						n++
						batch[i] = data(n)
					}
					count, err := path.batch(batch)
					if err != nil || count != len(batch) {
						b.Fatal(fmt.Errorf("batch inserted %d: %v", count, err))
					}
				}
				b.ReportMetric(32, "rows/op")
			})
			b.Run("update", func(b *testing.B) {
				setup(b)
				for b.Loop() {
					if err := path.update(seed); err != nil {
						b.Fatal(err)
					}
				}
			})
			b.Run("delete", func(b *testing.B) {
				setup(b)
				var n uint64
				for b.Loop() {
					b.StopTimer()
					n++
					row := data(n)
					if err := scanRecord(pool.QueryRow(ctx, insertSQL, row.id, row.record.Email, row.record.Name)); err != nil {
						b.Fatal(err)
					}
					b.StartTimer()
					if err := path.delete(row); err != nil {
						b.Fatal(err)
					}
				}
			})
			b.Run("transaction_find_by_id", func(b *testing.B) {
				setup(b)
				for b.Loop() {
					if err := path.txRead(seed); err != nil {
						b.Fatal(err)
					}
				}
			})
			b.Run("contended_update", func(b *testing.B) {
				setup(b)
				b.ResetTimer()
				b.RunParallel(func(pb *testing.PB) {
					for pb.Next() {
						if err := path.update(seed); err != nil {
							b.Error(err)
							return
						}
					}
				})
			})
		})
	}
}
