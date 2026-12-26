package runtime

import (
	"context"
	"errors"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

func (e *ObservedExecutor) Exec(ctx context.Context, sql string, args ...any) (pgconn.CommandTag, error) {
	ctx, op := e.start(ctx, sql, len(args), 1, false)
	tag, err := e.executor.Exec(ctx, sql, args...)
	op.finish(ctx, err)
	return tag, err
}
func (e *ObservedExecutor) QueryRow(ctx context.Context, sql string, args ...any) pgx.Row {
	ctx, op := e.start(ctx, sql, len(args), 1, false)
	return &observedRow{Row: e.executor.QueryRow(ctx, sql, args...), ctx: ctx, op: op}
}

type observedRow struct {
	pgx.Row
	ctx context.Context
	op  *observation
}

func (r *observedRow) Scan(dest ...any) error {
	err := r.Row.Scan(dest...)
	r.op.finish(r.ctx, err)
	return err
}
func (e *ObservedExecutor) Query(ctx context.Context, sql string, args ...any) (pgx.Rows, error) {
	ctx, op := e.start(ctx, sql, len(args), 1, false)
	rows, err := e.executor.Query(ctx, sql, args...)
	if err != nil {
		op.finish(ctx, err)
		return nil, err
	}
	return &observedRows{Rows: rows, ctx: ctx, op: op}, nil
}

type observedRows struct {
	pgx.Rows
	ctx context.Context
	op  *observation
}

func (r *observedRows) Close() { r.Rows.Close(); r.op.finish(r.ctx, r.Rows.Err()) }
func (r *observedRows) Next() bool {
	ok := r.Rows.Next()
	if !ok {
		r.op.finish(r.ctx, r.Rows.Err())
	}
	return ok
}
func (r *observedRows) Scan(dest ...any) error {
	err := r.Rows.Scan(dest...)
	if err != nil {
		r.op.finish(r.ctx, err)
	}
	return err
}
func (r *observedRows) Values() ([]any, error) {
	v, err := r.Rows.Values()
	if err != nil {
		r.op.finish(r.ctx, err)
	}
	return v, err
}

// Begin retains instrumentation when the generated client enters a nested transaction.
func (e *ObservedExecutor) Begin(ctx context.Context) (pgx.Tx, error) {
	b, ok := e.executor.(interface {
		Begin(context.Context) (pgx.Tx, error)
	})
	if !ok {
		return nil, errors.New("executor does not support PostgreSQL transactions")
	}
	tx, err := b.Begin(ctx)
	if err != nil {
		return nil, err
	}
	return &observedTx{Tx: tx, child: &ObservedExecutor{executor: tx, obs: e.obs}}, nil
}

type observedTx struct {
	pgx.Tx
	child *ObservedExecutor
}

func (t *observedTx) observation() *ObservedExecutor            { return t.child }
func (t *observedTx) Begin(ctx context.Context) (pgx.Tx, error) { return t.child.Begin(ctx) }
func (t *observedTx) Exec(ctx context.Context, sql string, args ...any) (pgconn.CommandTag, error) {
	return t.child.Exec(ctx, sql, args...)
}
func (t *observedTx) Query(ctx context.Context, sql string, args ...any) (pgx.Rows, error) {
	return t.child.Query(ctx, sql, args...)
}
func (t *observedTx) QueryRow(ctx context.Context, sql string, args ...any) pgx.Row {
	return t.child.QueryRow(ctx, sql, args...)
}
func (t *observedTx) SendBatch(ctx context.Context, b *pgx.Batch) pgx.BatchResults {
	return t.child.SendBatch(ctx, b)
}

func (e *ObservedExecutor) SendBatch(ctx context.Context, batch *pgx.Batch) pgx.BatchResults {
	n := 0
	for _, q := range batch.QueuedQueries {
		n += len(q.Arguments)
	}
	ctx, op := e.start(ctx, "BATCH", n, batch.Len(), true)
	b, ok := e.executor.(interface {
		SendBatch(context.Context, *pgx.Batch) pgx.BatchResults
	})
	if !ok {
		err := errors.New("executor does not support PostgreSQL batches")
		op.finish(ctx, err)
		return failedBatch{err}
	}
	return &observedBatch{BatchResults: b.SendBatch(ctx, batch), ctx: ctx, op: op}
}

type observedBatch struct {
	pgx.BatchResults
	ctx      context.Context
	op       *observation
	firstErr error
}

func (b *observedBatch) Close() error {
	err := b.BatchResults.Close()
	b.op.finish(b.ctx, errors.Join(b.firstErr, err))
	return err
}
func (b *observedBatch) QueryRow() pgx.Row { return batchRow{Row: b.BatchResults.QueryRow(), batch: b} }

type batchRow struct {
	pgx.Row
	batch *observedBatch
}

func (r batchRow) Scan(dest ...any) error {
	err := r.Row.Scan(dest...)
	if err != nil && r.batch.firstErr == nil {
		r.batch.firstErr = err
	}
	return err
}

type failedBatch struct{ err error }

func (f failedBatch) Exec() (pgconn.CommandTag, error) { return pgconn.CommandTag{}, f.err }
func (f failedBatch) Query() (pgx.Rows, error)         { return nil, f.err }
func (f failedBatch) QueryRow() pgx.Row                { return f }
func (f failedBatch) Scan(...any) error                { return f.err }
func (f failedBatch) Close() error                     { return f.err }
