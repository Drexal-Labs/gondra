// Package runtime executes the PostgreSQL queries emitted by the Gondra compiler.
package runtime

import (
	"context"
	"errors"
	"fmt"
	"strconv"
	"strings"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

// Executor is implemented by both *pgxpool.Pool and pgx.Tx.
type Executor interface {
	Exec(context.Context, string, ...any) (pgconn.CommandTag, error)
	Query(context.Context, string, ...any) (pgx.Rows, error)
	QueryRow(context.Context, string, ...any) pgx.Row
}

// Open establishes a healthy pool whose ownership passes to the caller.
func Open(ctx context.Context, url string, typeNames ...string) (*pgxpool.Pool, error) {
	config, err := pgxpool.ParseConfig(url)
	if err != nil {
		return nil, fmt.Errorf("configure PostgreSQL: %w", err)
	}
	if len(typeNames) > 0 {
		config.AfterConnect = func(ctx context.Context, conn *pgx.Conn) error {
			_, err := conn.LoadTypes(ctx, typeNames)
			return err // LoadTypes registers the discovered types and their dependencies.
		}
	}
	pool, err := pgxpool.NewWithConfig(ctx, config)
	if err != nil {
		return nil, fmt.Errorf("configure PostgreSQL pool: %w", err)
	}
	if err := pool.Ping(ctx); err != nil {
		pool.Close()
		return nil, fmt.Errorf("connect to PostgreSQL: %w", err)
	}
	return pool, nil
}

var (
	ErrNotFound   = errors.New("record not found")
	ErrUnique     = errors.New("unique constraint violation")
	ErrForeignKey = errors.New("foreign key constraint violation")
)

// Translate classifies common errors and preserves the original error for errors.As.
func Translate(err error) error {
	if errors.Is(err, pgx.ErrNoRows) {
		return fmt.Errorf("%w: %w", ErrNotFound, err)
	}
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) {
		switch pgErr.Code {
		case "23505":
			return fmt.Errorf("%w: %w", ErrUnique, err)
		case "23503":
			return fmt.Errorf("%w: %w", ErrForeignKey, err)
		}
	}
	return err
}

// Insert builds a statement from compiler-quoted identifiers. Data travels in
// the separate positional arguments passed to the executor.
func Insert(table string, columns []string, returning string) string {
	return insertValues(table, columns) + " RETURNING " + returning
}

func insertValues(table string, columns []string) string {
	if len(columns) == 0 {
		return "INSERT INTO " + table + " DEFAULT VALUES"
	}
	var sql strings.Builder
	sql.WriteString("INSERT INTO " + table + " (" + strings.Join(columns, ", ") + ") VALUES (")
	for index := range columns {
		if index != 0 {
			sql.WriteString(", ")
		}
		sql.WriteByte('$')
		sql.WriteString(strconv.Itoa(index + 1))
	}
	sql.WriteByte(')')
	return sql.String()
}
