// Command seed idempotently creates the example account in the selected database.
package main

import (
	"context"
	"fmt"
	"os"
	"time"

	"github.com/Drexal-Labs/gondra/examples/basic/db"
)

func Seed(ctx context.Context, client *db.Client) error {
	_, err := client.User.Upsert().ByEmail("seed@example.com").SetName("Example user").Save(ctx)
	return err
}

func main() {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	if err := run(ctx); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func run(ctx context.Context) error {
	client, err := db.Open(ctx)
	if err != nil {
		return err
	}
	defer client.Close()
	return Seed(ctx, client)
}
