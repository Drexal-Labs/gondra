package runtime

import (
	"context"
	"errors"
	"strings"
)

// Field selects a generated column and binds its result directly into a model.
type Field[T any] struct {
	Column string
	Dest   func(*T) any
}

func Projection[T any](fields []Field[T], all string) (string, error) {
	if len(fields) == 0 {
		return all, nil
	}
	columns := make([]string, len(fields))
	seen := map[string]bool{}
	for i, f := range fields {
		if f.Column == "" || f.Dest == nil || seen[f.Column] {
			return "", errors.New("invalid or duplicate selected field")
		}
		seen[f.Column] = true
		columns[i] = f.Column
	}
	return strings.Join(columns, ", "), nil
}
func ScanSelected[T any](row Scanner, fields []Field[T], full func(Scanner, ...any) (*T, error), extra ...any) (*T, error) {
	if len(fields) == 0 {
		return full(row, extra...)
	}
	var result T
	dest := make([]any, len(fields))
	for i, f := range fields {
		dest[i] = f.Dest(&result)
	}
	if err := row.Scan(append(dest, extra...)...); err != nil {
		return nil, Translate(err)
	}
	return &result, nil
}
func Scalar[T any](ctx context.Context, exec Executor, table, expr string, predicates []Predicate) (T, error) {
	var value T
	sql, args, err := Select(table, expr, Query{Predicates: predicates})
	if err != nil {
		return value, err
	}
	err = exec.QueryRow(ctx, sql, args...).Scan(&value)
	return value, Translate(err)
}
func Exists(ctx context.Context, exec Executor, table string, predicates []Predicate) (bool, error) {
	sql, args, err := Select(table, "1", Query{Predicates: predicates})
	if err != nil {
		return false, err
	}
	var found bool
	err = exec.QueryRow(ctx, "SELECT EXISTS ("+sql+")", args...).Scan(&found)
	return found, Translate(err)
}
