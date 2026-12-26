package integration_test

import (
	"context"
	"errors"
	"testing"

	"github.com/Drexal-Labs/gondra/examples/basic/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/Drexal-Labs/gondra/runtime"
)

func TestGeneratedClient(t *testing.T) {
	url, _ := testdb.Start(t, "../examples/basic/db/schema.sql")
	t.Setenv("DATABASE_URL", url)
	ctx := t.Context()
	client, err := db.Open(ctx)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(client.Close)

	const email = "o'hara@example.com"
	created, err := client.User.Create().SetEmail(email).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if created.ID == "" || created.Email != email || created.Name != nil {
		t.Fatalf("unexpected created user: %+v", created)
	}
	found, err := client.User.FindUnique().ByEmail(ctx, email)
	if err != nil || found.ID != created.ID || found.Name != nil {
		t.Fatalf("find by email: got %+v, %v", found, err)
	}
	other, err := client.User.Create().SetEmail("named@example.com").SetName("Ada").Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	found, err = client.User.FindUnique().ByID(ctx, other.ID)
	if err != nil || found.Email != other.Email || found.Name == nil || *found.Name != "Ada" {
		t.Fatalf("find by ID: got %+v, %v", found, err)
	}
	if _, err := client.User.Create().SetEmail(email).Save(ctx); !errors.Is(err, runtime.ErrUnique) {
		t.Errorf("duplicate email: got %v", err)
	}
	if _, err := client.User.FindUnique().ByEmail(ctx, "missing@example.com"); !errors.Is(err, runtime.ErrNotFound) {
		t.Errorf("missing email: got %v", err)
	}
	canceled, cancel := context.WithCancel(ctx)
	cancel()
	if _, err := client.User.FindUnique().ByEmail(canceled, email); !errors.Is(err, context.Canceled) {
		t.Errorf("canceled query: got %v", err)
	}
}
