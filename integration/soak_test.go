package integration_test

import (
	"context"
	"fmt"
	"math/rand/v2"
	"os"
	"strconv"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/Drexal-Labs/gondra/examples/basic/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
)

func workloadSize(t *testing.T, key string, fallback, max int) int {
	t.Helper()
	raw := os.Getenv(key)
	if raw == "" {
		return fallback
	}
	n, err := strconv.Atoi(raw)
	if err != nil || n < 1 || n > max {
		t.Fatalf("%s must be between 1 and %d", key, max)
	}
	return n
}

// TestSoak exercises a larger persistent dataset with bounded concurrency.
// Set GONDRA_SOAK=1 to opt in; TESTING.md lists scale and duration controls.
func TestSoak(t *testing.T) {
	if os.Getenv("GONDRA_SOAK") != "1" {
		t.Skip("set GONDRA_SOAK=1 to run the PostgreSQL soak test")
	}
	rows := workloadSize(t, "GONDRA_SOAK_ROWS", 100_000, 10_000_000)
	workers := workloadSize(t, "GONDRA_SOAK_WORKERS", 8, 512)
	duration := 30 * time.Second
	if value := os.Getenv("GONDRA_SOAK_DURATION"); value != "" {
		var err error
		duration, err = time.ParseDuration(value)
		if err != nil || duration <= 0 {
			t.Fatal("GONDRA_SOAK_DURATION must be positive")
		}
	}
	_, pool := testdb.Start(t, "../examples/basic/db/schema.sql")
	ctx := t.Context()
	client := db.New(pool)
	if _, err := pool.Exec(ctx, `INSERT INTO "user" (email) SELECT 'soak-' || n || '@example.com' FROM generate_series(1,$1::int) AS n`, rows); err != nil {
		t.Fatal(err)
	}
	if _, err := pool.Exec(ctx, `ANALYZE "user"`); err != nil {
		t.Fatal(err)
	}
	var ops atomic.Uint64
	var wg sync.WaitGroup
	shared, stop := context.WithCancel(ctx)
	defer stop()
	until := time.Now().Add(duration)
	for i := range workers {
		wg.Go(func() {
			r := rand.New(rand.NewPCG(41, uint64(i)))
			for time.Now().Before(until) && shared.Err() == nil {
				email := fmt.Sprintf("soak-%d@example.com", 1+r.IntN(rows))
				op, cancel := context.WithTimeout(shared, 10*time.Second)
				err := client.Transaction(op, func(tx *db.Client) error {
					user, err := tx.User.FindUnique().ByEmail(op, email)
					if err != nil {
						return err
					}
					if user.Email != email {
						return fmt.Errorf("lookup returned unexpected row")
					}
					updated, err := tx.User.Update(user.ID).SetName("visited").Save(op)
					if err != nil {
						return err
					}
					if updated.Name == nil || *updated.Name != "visited" {
						return fmt.Errorf("update returned unexpected name")
					}
					return nil
				})
				cancel()
				if err != nil {
					if shared.Err() == nil {
						t.Error(err)
						stop()
					}
					return
				}
				ops.Add(1)
			}
		})
	}
	wg.Wait()
	n, err := client.User.Count(ctx)
	if err != nil || n != int64(rows) || ops.Load() == 0 {
		t.Fatalf("unexpected final rows=%d tx=%d err=%v", n, ops.Load(), err)
	}
	t.Logf("rows=%d workers=%d duration=%s committed_transactions=%d", rows, workers, duration, ops.Load())
}
