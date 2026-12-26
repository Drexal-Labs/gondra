package runtime

import (
	"context"
	"errors"
	"testing"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

func TestInsert(t *testing.T) {
	if got := Insert(`"user"`, []string{`"email"`, `"name"`}, `"id"`); got != `INSERT INTO "user" ("email", "name") VALUES ($1, $2) RETURNING "id"` {
		t.Fatal(got)
	}
	if got := Insert(`"user"`, nil, `"id"`); got != `INSERT INTO "user" DEFAULT VALUES RETURNING "id"` {
		t.Fatal(got)
	}
}

func TestTranslate(t *testing.T) {
	for _, tc := range []struct{ source, classified error }{
		{pgx.ErrNoRows, ErrNotFound}, {&pgconn.PgError{Code: "23505"}, ErrUnique},
		{&pgconn.PgError{Code: "23503"}, ErrForeignKey}, {context.Canceled, context.Canceled},
	} {
		err := Translate(tc.source)
		if !errors.Is(err, tc.classified) || !errors.Is(err, tc.source) {
			t.Fatalf("Translate(%v) = %v", tc.source, err)
		}
	}
}

func TestOpenRejectsInvalidConfiguration(t *testing.T) {
	pool, err := Open(t.Context(), "postgres://localhost:invalid/test")
	if pool != nil || err == nil {
		t.Fatalf("invalid PostgreSQL URL: got pool %v, error %v", pool, err)
	}
}
