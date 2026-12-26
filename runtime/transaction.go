package runtime

import (
	"context"
	"errors"

	"github.com/jackc/pgx/v5"
)

// WithTx commits a successful callback, rolls back errors and panics, and uses
// pgx savepoints when the executor is already inside a transaction.
func WithTx(ctx context.Context, executor Executor, callback func(Executor) error) error {
	beginner, ok := executor.(interface {
		Begin(context.Context) (pgx.Tx, error)
	})
	if !ok {
		return errors.New("executor does not support PostgreSQL transactions")
	}
	return Translate(pgx.BeginFunc(ctx, beginner, func(tx pgx.Tx) error { return callback(tx) }))
}
