// Package testdb starts a fresh database for integration tests and benchmarks.
package testdb

import (
	"context"
	"os"
	"testing"
	"time"

	"github.com/Drexal-Labs/gondra/runtime"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/testcontainers/testcontainers-go"
	"github.com/testcontainers/testcontainers-go/modules/postgres"
)

const Image = "postgres:17-alpine@sha256:266d3c257594e195b309ae9d1805e54c788f1d7b375f56bf6c367aac6c917e7b"

// Start gives each caller its own container and applies the generated schema.
// The pool and the container are released after the test or benchmark completes.
func Start(t testing.TB, schemaPath string) (string, *pgxpool.Pool) {
	t.Helper()
	var ddl []byte
	if schemaPath != "" {
		var err error
		ddl, err = os.ReadFile(schemaPath)
		if err != nil {
			t.Fatal(err)
		}
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Minute)
	defer cancel()
	container, err := postgres.Run(ctx, Image, postgres.WithDatabase("gondra"), postgres.WithUsername("gondra"), postgres.WithPassword("gondra"), postgres.BasicWaitStrategies())
	if container != nil {
		testcontainers.CleanupContainer(t, container)
	}
	if err != nil {
		t.Fatalf("start PostgreSQL container: %v", err)
	}
	url, err := container.ConnectionString(ctx, "sslmode=disable")
	if err != nil {
		t.Fatal(err)
	}
	pool, err := runtime.Open(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(pool.Close)
	if len(ddl) != 0 {
		if _, err = pool.Exec(ctx, string(ddl)); err != nil {
			t.Fatalf("apply generated schema: %v", err)
		}
	}
	return url, pool
}
