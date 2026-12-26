package integration_test

import (
	"context"
	"errors"
	"fmt"
	"sync"
	"testing"
	"time"

	"github.com/Drexal-Labs/gondra/examples/basic/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/Drexal-Labs/gondra/runtime"
	"github.com/jackc/pgx/v5/pgxpool"
)

func TestPoolAndTransactions(t *testing.T) {
	url, pool := testdb.Start(t, "../examples/basic/db/schema.sql")
	ctx := t.Context()
	client := db.New(pool)
	t.Run("rollback and isolation", func(t *testing.T) {
		stop := errors.New("abort")
		const email = "uncommitted@example.com"
		err := runtime.WithTx(ctx, pool, func(tx runtime.Executor) error {
			if _, err := db.New(tx).User.Create().SetEmail(email).Save(ctx); err != nil {
				return err
			}
			if _, err := client.User.FindUnique().ByEmail(ctx, email); !errors.Is(err, runtime.ErrNotFound) {
				return fmt.Errorf("outside transaction: %v", err)
			}
			return stop
		})
		if !errors.Is(err, stop) {
			t.Fatal(err)
		}
		if _, err := client.User.FindUnique().ByEmail(ctx, email); !errors.Is(err, runtime.ErrNotFound) {
			t.Fatalf("rolled-back row: %v", err)
		}
	})
	t.Run("pool exhaustion and recovery", func(t *testing.T) {
		config, err := pgxpool.ParseConfig(url)
		if err != nil {
			t.Fatal(err)
		}
		config.MaxConns = 1
		small, err := pgxpool.NewWithConfig(ctx, config)
		if err != nil {
			t.Fatal(err)
		}
		defer small.Close()
		conn, err := small.Acquire(ctx)
		if err != nil {
			t.Fatal(err)
		}
		deadline, cancel := context.WithTimeout(ctx, 50*time.Millisecond)
		defer cancel()
		_, err = db.New(small).User.FindUnique().ByEmail(deadline, "unavailable")
		conn.Release()
		if !errors.Is(err, context.DeadlineExceeded) {
			t.Fatalf("exhausted pool: %v", err)
		}
		if err := small.Ping(ctx); err != nil {
			t.Fatal(err)
		}
	})
	t.Run("concurrent creates and unique lookups", func(t *testing.T) {
		var workers sync.WaitGroup
		for n := range 16 {
			workers.Go(func() {
				email := fmt.Sprintf("concurrent-%d@example.com", n)
				created, err := client.User.Create().SetEmail(email).Save(ctx)
				if err != nil {
					t.Error(err)
					return
				}
				found, err := client.User.FindUnique().ByEmail(ctx, email)
				if err != nil || found.ID != created.ID {
					t.Errorf("lookup %s: %+v %v", email, found, err)
				}
			})
		}
		workers.Wait()
	})
}
