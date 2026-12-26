package benchmarks_test

import (
	"bytes"
	"testing"

	"github.com/Drexal-Labs/gondra/examples/basic/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/Drexal-Labs/gondra/runtime"
	"github.com/jackc/pgx/v5/pgproto3"
)

func BenchmarkFindUnique(b *testing.B) {
	_, pool := testdb.Start(b, "../examples/basic/db/schema.sql")
	ctx := b.Context()
	// Both paths look up the same row in the same 10,000-row unique index,
	// use the same warm pool, and decode the same fields.
	_, err := pool.Exec(ctx, `INSERT INTO "user" ("email") SELECT 'user' || n || '@example.com' FROM generate_series(1, 10000) AS n`)
	if err != nil {
		b.Fatal(err)
	}
	if _, err := pool.Exec(ctx, `ANALYZE "user"`); err != nil {
		b.Fatal(err)
	}
	const email = "user5000@example.com"
	for _, path := range []struct {
		name    string
		prepare func(runtime.Executor) func() error
	}{
		{"gondra", func(executor runtime.Executor) func() error {
			client := db.New(executor)
			return func() error { _, err := client.User.FindUnique().ByEmail(ctx, email); return err }
		}},
		{"pgx", func(executor runtime.Executor) func() error {
			return func() error {
				var u db.User
				return executor.QueryRow(ctx, `SELECT "id", "email", "name" FROM "user" WHERE "email" = $1`, email).Scan(&u.ID, &u.Email, &u.Name)
			}
		}},
	} {
		b.Run(path.name, func(b *testing.B) {
			// Sample a warm synchronous query on a checked-out connection; the
			// protocol trace is disabled throughout the timed measurement.
			conn, err := pool.Acquire(ctx)
			if err != nil {
				b.Fatal(err)
			}
			rounds := func() int {
				defer conn.Release()
				sample := path.prepare(conn)
				if err := sample(); err != nil {
					b.Fatal(err)
				}
				frontend := conn.Conn().PgConn().Frontend()
				var trace bytes.Buffer
				frontend.Trace(&trace, pgproto3.TracerOptions{SuppressTimestamps: true})
				defer frontend.Untrace()
				if err := sample(); err != nil {
					b.Fatal(err)
				}
				return bytes.Count(trace.Bytes(), []byte("ReadyForQuery"))
			}()
			if rounds == 0 {
				b.Fatal("no PostgreSQL synchronization response recorded")
			}
			lookup := path.prepare(pool)
			b.ReportAllocs()
			for b.Loop() {
				if err := lookup(); err != nil {
					b.Fatal(err)
				}
			}
			duration := b.Elapsed().Seconds()
			b.ReportMetric(float64(rounds), "roundtrips/op")
			b.ReportMetric(float64(b.N)/duration, "ops/s")
			b.ReportMetric(duration*1000/float64(b.N), "ms/op")
		})
	}
}
