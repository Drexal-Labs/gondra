package runtime

import (
	"fmt"
	"strconv"
	"strings"
)

// Relation identifies the generated columns linking a relation to its target.
// Implicit many-to-many relations additionally identify the join table.
type Relation struct {
	Table                       string
	Local, Remote               []string
	Join, JoinLocal, JoinRemote string
}
type RelatedFilter struct {
	Relation Relation
	Filters  []Predicate
}
type Delta struct {
	Value    any
	Subtract bool
}

func (s *statement) predicates(table, qualifier string, filters []Predicate, joint string, depth int) error {
	for i, p := range filters {
		if i != 0 {
			s.WriteString(" " + joint + " ")
		}
		switch p.Op {
		case "AND", "OR", "NOT":
			children, ok := p.Value.([]Predicate)
			if !ok {
				return fmt.Errorf("invalid predicate group")
			}
			if p.Op == "NOT" {
				s.WriteString("NOT ")
			}
			s.WriteByte('(')
			if len(children) == 0 {
				if p.Op == "OR" {
					s.WriteString("FALSE")
				} else {
					s.WriteString("TRUE")
				}
			}
			op := "AND"
			if p.Op == "OR" {
				op = "OR"
			}
			if err := s.predicates(table, qualifier, children, op, depth); err != nil {
				return err
			}
			s.WriteByte(')')
		case "LINKED":
			if err := s.linked(table, p.Value); err != nil {
				return err
			}
		case "RELATION":
			filter, ok := p.Value.(RelatedFilter)
			if !ok {
				return fmt.Errorf("invalid relation filter")
			}
			rel := filter.Relation
			if len(rel.Local) == 0 || len(rel.Local) != len(rel.Remote) {
				return fmt.Errorf("invalid relation keys")
			}
			// Generated physical table names are quoted. Pick an alias distinct from all physical table names including self-relations.
			alias := `"__gondra.related.` + strconv.Itoa(depth) + `"`
			if alias == table {
				alias = `"__gondra.related.alt.` + strconv.Itoa(depth) + `"`
			}
			s.WriteString("EXISTS (SELECT 1 FROM " + rel.Table + " AS " + alias)
			if rel.Join != "" {
				link := `"__gondra.link.` + strconv.Itoa(depth) + `"`
				if link == table {
					link = `"__gondra.link.alt.` + strconv.Itoa(depth) + `"`
				}
				s.WriteString(" JOIN " + rel.Join + " AS " + link + " ON " + link + "." + rel.JoinRemote + " = " + alias + "." + rel.Remote[0] + " WHERE " + link + "." + rel.JoinLocal + " = " + table + "." + rel.Local[0])
			} else {
				s.WriteString(" WHERE ")
				for i, local := range rel.Local {
					if i != 0 {
						s.WriteString(" AND ")
					}
					s.WriteString(alias + "." + rel.Remote[i] + " = " + table + "." + local)
				}
			}
			if len(filter.Filters) > 0 {
				s.WriteString(" AND (")
				if err := s.predicates(alias, alias+".", filter.Filters, "AND", depth+1); err != nil {
					return err
				}
				s.WriteByte(')')
			}
			s.WriteByte(')')
		default:
			if err := s.leaf(qualifier+p.Column, p); err != nil {
				return err
			}
		}
	}
	return nil
}

func (s *statement) leaf(col string, p Predicate) error {
	switch p.Op {
	case "=", "!=", "<>", "<", "<=", ">", ">=", "LIKE", "ILIKE", "@>", "<@", "&&", "?":
		s.WriteString(col + " " + p.Op + " " + s.bind(p.Value))
	case "IN", "NOT IN":
		op := " = ANY("
		if p.Op == "NOT IN" {
			op = " <> ALL("
		}
		s.WriteString(col + op + s.bind(p.Value) + ")")
	case "IS NULL", "IS NOT NULL":
		s.WriteString(col + " " + p.Op)
	case "PREFIX", "SUFFIX", "CONTAINS":
		value, ok := p.Value.(string)
		if !ok {
			return fmt.Errorf("expected a string match")
		}
		escaped := strings.NewReplacer("\\", "\\\\", "%", "\\%", "_", "\\_").Replace(value)
		if p.Op != "PREFIX" {
			escaped = "%" + escaped
		}
		if p.Op != "SUFFIX" {
			escaped += "%"
		}
		s.WriteString(col + " LIKE " + s.bind(escaped) + ` ESCAPE E'\\'`)
	case "FULLTEXT":
		s.WriteString("to_tsvector('simple', " + col + ") @@ plainto_tsquery('simple', " + s.bind(p.Value) + ")")
	default:
		return fmt.Errorf("unknown PostgreSQL predicate operator %q", p.Op)
	}
	return nil
}
