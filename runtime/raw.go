package runtime

import (
	"context"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

// RawQuery binds values separately from application-supplied SQL.
type RawQuery struct {
	executor Executor
	sql      string
	args     []any
}

func Raw(executor Executor, sql string, args ...any) RawQuery { return RawQuery{executor, sql, args} }
func (q RawQuery) Exec(ctx context.Context) (pgconn.CommandTag, error) {
	tag, err := q.executor.Exec(ctx, q.sql, q.args...)
	return tag, Translate(err)
}
func (q RawQuery) Scan(ctx context.Context, dest ...any) error {
	return Translate(q.executor.QueryRow(ctx, q.sql, q.args...).Scan(dest...))
}
func (q RawQuery) Rows(ctx context.Context) (pgx.Rows, error) {
	rows, err := q.executor.Query(ctx, q.sql, q.args...)
	return rows, Translate(err)
}

// Collect scans a raw query using the supplied pgx row mapping function.
func Collect[T any](ctx context.Context, q RawQuery, read pgx.RowToFunc[T]) ([]T, error) {
	rows, err := q.Rows(ctx)
	if err != nil {
		return nil, err
	}
	records, err := pgx.CollectRows(rows, read)
	return records, Translate(err)
}
