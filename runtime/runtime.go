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
	return OpenPool(ctx, url, Options{}, typeNames...)
}

// OpenPool applies explicit connection limits before establishing a healthy pool.
func OpenPool(ctx context.Context, url string, options Options, typeNames ...string) (*pgxpool.Pool, error) {
	if err := options.validate(); err != nil {
		return nil, err
	}
	config, err := pgxpool.ParseConfig(url)
	if err != nil {
		return nil, errors.New("invalid PostgreSQL connection configuration")
	}
	if options.MaxConns > 0 {
		config.MaxConns = options.MaxConns
	}
	if options.MinConns > 0 {
		config.MinConns = options.MinConns
	}
	if config.MinConns > config.MaxConns {
		return nil, errors.New("minimum PostgreSQL connections exceeds pool maximum")
	}
	if len(typeNames) > 0 {
		typeNames = append([]string(nil), typeNames...)
		config.AfterConnect = func(ctx context.Context, conn *pgx.Conn) error {
			// PostgreSQL can truncate or rename an automatically created array type.
			// Resolve its catalog name by OID instead of assuming an underscore prefix.
			var arrays []string
			err := conn.QueryRow(ctx, `SELECT ARRAY(
                SELECT DISTINCT n.nspname || '.' || a.typname
                FROM pg_catalog.pg_type t
                JOIN pg_catalog.pg_type a ON a.oid = t.typarray
                JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace
                WHERE t.typtype='e' AND (
                    (pg_catalog.pg_type_is_visible(t.oid) AND t.typname = ANY($1::text[]))
                    OR n.nspname || '.' || t.typname = ANY($1::text[]))
            )`, typeNames).Scan(&arrays)
			if err != nil {
				return err
			}
			names := make([]string, 0, len(typeNames)+len(arrays))
			names = append(names, typeNames...)
			_, err = conn.LoadTypes(ctx, append(names, arrays...))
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
