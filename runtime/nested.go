package runtime

import (
	"context"
	"fmt"
	"strings"
)

// Nested keeps related writes on the same transaction as the root mutation.
type Nested[T, C any] struct {
	Before []func(context.Context, Executor, *C) error
	After  []func(context.Context, Executor, *T) error
}

func (n Nested[T, C]) Active() bool { return len(n.Before)+len(n.After) > 0 }
func Mutate[T, C any](ctx context.Context, exec Executor, values C, n Nested[T, C], body func(Executor, *C) (*T, error)) (*T, error) {
	if !n.Active() {
		return body(exec, &values)
	}
	var result *T
	err := WithTx(ctx, exec, func(tx Executor) error {
		for _, prepare := range n.Before {
			if err := prepare(ctx, tx, &values); err != nil {
				return err
			}
		}
		row, err := body(tx, &values)
		if err != nil {
			return err
		}
		for _, apply := range n.After {
			if err := apply(ctx, tx, row); err != nil {
				return err
			}
		}
		result = row
		return nil
	})
	if err != nil {
		return nil, err
	}
	return result, nil
}

// Scope returns predicates matching only the related records of a single parent.
func (r Relation) Scope(values ...any) []Predicate {
	filters := make([]Predicate, 0, len(values))
	if r.Join == "" {
		for i, v := range values {
			filters = append(filters, Predicate{Column: r.Remote[i], Op: "=", Value: v})
		}
		return filters
	}
	return []Predicate{{Op: "LINKED", Value: linkScope{r, values[0]}}}
}

type linkScope struct {
	Relation Relation
	Value    any
}

// SetLinks attaches or detaches a set of target keys atomically.
func SetLinks(ctx context.Context, exec Executor, r Relation, attach bool, parent any, targets []any) error {
	if len(targets) == 0 {
		return nil
	}
	return WithTx(ctx, exec, func(tx Executor) error {
		for start := 0; start < len(targets); start += 65534 {
			chunk := targets[start:min(start+65534, len(targets))]
			var s statement
			parentArg := s.bind(parent)
			var binds []string
			for _, target := range chunk {
				arg := s.bind(target)
				if attach {
					arg = "(" + parentArg + ", " + arg + ")"
				}
				binds = append(binds, arg)
			}
			var sql string
			if attach {
				sql = "INSERT INTO " + r.Join + " (" + r.JoinLocal + ", " + r.JoinRemote + ") VALUES " + strings.Join(binds, ", ") + " ON CONFLICT DO NOTHING"
			} else {
				sql = "DELETE FROM " + r.Join + " WHERE " + r.JoinLocal + " = " + parentArg + " AND " + r.JoinRemote + " IN (" + strings.Join(binds, ", ") + ")"
			}
			if _, err := tx.Exec(ctx, sql, s.args...); err != nil {
				return Translate(err)
			}
		}
		return nil
	})
}
func (s *statement) linked(table string, value any) error {
	v, ok := value.(linkScope)
	if !ok {
		return fmt.Errorf("invalid link predicate")
	}
	r := v.Relation
	s.WriteString("EXISTS (SELECT 1 FROM " + r.Join + " WHERE " + r.Join + "." + r.JoinLocal + " = " + s.bind(v.Value) + " AND " + r.Join + "." + r.JoinRemote + " = " + table + "." + r.Remote[0] + ")")
	return nil
}

// DetachForDelete locks a matched target before clearing the owning nullable
// foreign key. Both changes use the enclosing generated mutation transaction.
func DetachForDelete(ctx context.Context, tx Executor, owner, target string, foreign []string, ownerKey, targetScope []Predicate) (bool, error) {
	sql, args, err := Select(target, "1", Query{Predicates: targetScope})
	if err != nil {
		return false, err
	}
	rows, err := tx.Query(ctx, sql+" FOR UPDATE", args...)
	if err != nil {
		return false, Translate(err)
	}
	found := rows.Next()
	rows.Close()
	if err = rows.Err(); err != nil {
		return false, Translate(err)
	}
	if !found {
		return false, nil
	}
	sql, args, err = Update(owner, "", foreign, make([]any, len(foreign)), ownerKey)
	if err != nil {
		return false, err
	}
	tag, err := tx.Exec(ctx, sql, args...)
	if err != nil {
		return false, Translate(err)
	}
	if tag.RowsAffected() != 1 {
		return false, ErrNotFound
	}
	return true, nil
}
