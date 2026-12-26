package runtime

import (
	"errors"
	"fmt"
	"slices"
	"strconv"
	"strings"
)

// The generated client supplies quoted identifiers. Values, limits, and offsets
// are always bound separately. Predicate operators are limited to this SQL dialect.
type Predicate struct {
	Column string
	Op     string
	Value  any
}

type Order struct {
	Column string
	Desc   bool
}

type Query struct {
	Predicates    []Predicate
	Orders        []Order
	Limit, Offset *int
}

type statement struct {
	strings.Builder
	args []any
}

func (s *statement) bind(value any) string {
	s.args = append(s.args, value)
	return "$" + strconv.Itoa(len(s.args))
}

func (s *statement) where(predicates []Predicate) error {
	for i, p := range predicates {
		if i == 0 {
			s.WriteString(" WHERE ")
		} else {
			s.WriteString(" AND ")
		}
		s.WriteString(p.Column)
		switch p.Op {
		case "=", "!=", "<>", "<", "<=", ">", ">=", "LIKE", "ILIKE":
			s.WriteString(" " + p.Op + " " + s.bind(p.Value))
		case "IN":
			s.WriteString(" = ANY(" + s.bind(p.Value) + ")")
		case "IS NULL", "IS NOT NULL":
			s.WriteString(" " + p.Op)
		default:
			return fmt.Errorf("unknown PostgreSQL predicate operator %q", p.Op)
		}
	}
	return nil
}

func (s *statement) returning(columns string) {
	if columns != "" {
		s.WriteString(" RETURNING " + columns)
	}
}

// Select returns a parameterized SELECT and the ordered bind values.
func Select(table, columns string, query Query) (string, []any, error) {
	var s statement
	s.WriteString("SELECT " + columns + " FROM " + table)
	if err := s.where(query.Predicates); err != nil {
		return "", nil, err
	}
	for i, order := range query.Orders {
		if i == 0 {
			s.WriteString(" ORDER BY ")
		} else {
			s.WriteString(", ")
		}
		s.WriteString(order.Column)
		if order.Desc {
			s.WriteString(" DESC")
		} else {
			s.WriteString(" ASC")
		}
	}
	if query.Limit != nil {
		if *query.Limit < 0 {
			return "", nil, errors.New("limit must be nonnegative")
		}
		s.WriteString(" LIMIT " + s.bind(*query.Limit))
	}
	if query.Offset != nil {
		if *query.Offset < 0 {
			return "", nil, errors.New("offset must be nonnegative")
		}
		s.WriteString(" OFFSET " + s.bind(*query.Offset))
	}
	return s.String(), s.args, nil
}

func Update(table, returning string, columns []string, values []any, predicates []Predicate) (string, []any, error) {
	if len(columns) == 0 || len(columns) != len(values) {
		return "", nil, errors.New("update requires a value for each changed column")
	}
	var s statement
	s.WriteString("UPDATE " + table + " SET ")
	for i, column := range columns {
		if i > 0 {
			s.WriteString(", ")
		}
		s.WriteString(column + " = " + s.bind(values[i]))
	}
	if err := s.where(predicates); err != nil {
		return "", nil, err
	}
	s.returning(returning)
	return s.String(), s.args, nil
}

func Delete(table, returning string, predicates []Predicate) (string, []any, error) {
	var s statement
	s.WriteString("DELETE FROM " + table)
	if err := s.where(predicates); err != nil {
		return "", nil, err
	}
	s.returning(returning)
	return s.String(), s.args, nil
}

// Upsert updates explicitly supplied non-key values on conflict. If the unique
// column is the only input, PostgreSQL still returns the matching row via RETURNING.
func Upsert(table, returning string, unique, columns []string) (string, error) {
	if len(unique) == 0 {
		return "", errors.New("upsert requires a unique field")
	}
	for _, key := range unique {
		if !slices.Contains(columns, key) {
			return "", errors.New("upsert requires all unique fields to be set")
		}
	}
	var updates []string
	for _, column := range columns {
		if !slices.Contains(unique, column) {
			updates = append(updates, column+" = EXCLUDED."+column)
		}
	}
	if len(updates) == 0 {
		key := unique[0]
		updates = append(updates, key+" = EXCLUDED."+key)
	}
	return insertValues(table, columns) + " ON CONFLICT (" + strings.Join(unique, ", ") + ") DO UPDATE SET " + strings.Join(updates, ", ") + " RETURNING " + returning, nil
}
