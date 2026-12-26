package main

import (
	"context"
	"fmt"
	"log"
	"os"
	"time"

	"github.com/Drexal-Labs/gondra/examples/basic/db"
)

func main() {
	if err := run(); err != nil {
		log.Fatal(err)
	}
}

func run() error {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	client, err := db.Open(ctx)
	if err != nil {
		return err
	}
	defer client.Close()
	email := fmt.Sprintf("gondra-%d@example.com", time.Now().UnixNano())
	if len(os.Args) == 2 {
		email = os.Args[1]
	}
	saved, err := client.User.Create().SetEmail(email).SetName("Philip").Save(ctx)
	if err != nil {
		return err
	}
	found, err := client.User.FindUnique().ByEmail(ctx, email)
	if err != nil {
		return err
	}
	if saved.ID != found.ID {
		return fmt.Errorf("expected ID %s, got %s", saved.ID, found.ID)
	}
	fmt.Printf("Retrieved %s with ID %s\n", found.Email, found.ID)
	return nil
}
