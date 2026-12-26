package integration_test

import (
	"errors"
	"testing"

	"github.com/Drexal-Labs/gondra/examples/basic/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/Drexal-Labs/gondra/runtime"
)

func TestCreateMany(t *testing.T) {
	_, pool := testdb.Start(t, "../examples/basic/db/schema.sql")
	client := db.New(pool)
	ctx := t.Context()
	create := func(email string) *db.UserCreate { return client.User.Create().SetEmail(email) }
	batch, err := client.User.CreateMany(ctx, create("first@example.com"), create("second@example.com"))
	if err != nil {
		t.Fatal(err)
	}
	if len(batch) != 2 || batch[0].Email != "first@example.com" || batch[1].Email != "second@example.com" || batch[0].ID == "" || batch[0].ID == batch[1].ID {
		t.Fatalf("unexpected batch results: %+v", batch)
	}

	_, err = client.User.CreateMany(ctx, create("third@example.com"), create("first@example.com"))
	if !errors.Is(err, runtime.ErrUnique) {
		t.Fatalf("expected unique violation, got %v", err)
	}
	_, err = client.User.FindUnique().ByEmail(ctx, "third@example.com")
	if !errors.Is(err, runtime.ErrNotFound) {
		t.Fatalf("batch was not rolled back: %v", err)
	}
	if _, err := client.User.CreateMany(ctx, create("fourth@example.com"), nil); err == nil {
		t.Fatal("nil builder accepted")
	}
	total, err := client.User.Count(ctx)
	if err != nil || total != 2 {
		t.Fatalf("unexpected count %d, %v", total, err)
	}
}
