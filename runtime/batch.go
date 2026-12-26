package runtime

import (
	"context"
	"fmt"

	"github.com/jackc/pgx/v5"
)

// Statement holds a generated query and its positional parameters.
type Statement struct {
	SQL  string
	Args []any
}

// BatchReturning sends all statements through pgx's batch protocol. PostgreSQL
// executes them in the current transaction or a single implicit transaction.
func BatchReturning[T any](ctx context.Context, executor Executor, statements []Statement, scan func(Scanner, ...any) (*T, error)) ([]*T, error) {
	result := make([]*T, 0, len(statements))
	if len(statements) == 0 {
		return result, nil
	}
	batcher, ok := executor.(interface {
		SendBatch(context.Context, *pgx.Batch) pgx.BatchResults
	})
	if !ok {
		return nil, fmt.Errorf("executor does not support PostgreSQL batches")
	}
	batch := &pgx.Batch{}
	for _, s := range statements {
		batch.Queue(s.SQL, s.Args...)
	}
	rows := batcher.SendBatch(ctx, batch)
	defer rows.Close()
	for range statements {
		record, err := scan(rows.QueryRow())
		if err != nil {
			return nil, Translate(err)
		}
		result = append(result, record)
	}
	if err := rows.Close(); err != nil {
		return nil, Translate(err)
	}
	return result, nil
}
