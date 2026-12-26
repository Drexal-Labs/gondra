package runtime

import (
	"context"
	"errors"
	"slices"
	"strings"
)

// WindowPage returns a page and its total count from the same statement snapshot,
// including when the offset falls beyond the final record.
func WindowPage[T any](ctx context.Context, exec Executor, table string, all []string, fields []Field[T], options Query, scan func(Scanner, ...any) (*T, error)) ([]*T, int64, error) {
	columns := all
	if len(fields) > 0 {
		if _, err := Projection(fields, ""); err != nil {
			return nil, 0, err
		}
		columns = make([]string, len(fields))
		for i, f := range fields {
			columns[i] = f.Column
		}
	}
	sql, args, err := pageSQL(table, columns, options)
	if err != nil {
		return nil, 0, err
	}
	rows, err := exec.Query(ctx, sql, args...)
	if err != nil {
		return nil, 0, Translate(err)
	}
	defer rows.Close()
	results := make([]*T, 0)
	var total int64
	for rows.Next() {
		// The left join emits one metadata-only row when the page is empty.
		if rows.RawValues()[len(columns)] == nil {
			dest := make([]any, len(columns)+2)
			dest[len(dest)-1] = &total
			if err := rows.Scan(dest...); err != nil {
				return nil, 0, Translate(err)
			}
			continue
		}
		record, err := ScanSelected(rows, fields, scan, nil, &total)
		if err != nil {
			return nil, 0, err
		}
		results = append(results, record)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, Translate(err)
	}
	return results, total, nil
}

func pageSQL(table string, columns []string, options Query) (string, []any, error) {
	var s statement
	available := slices.Clone(columns)
	var orders []string
	for _, o := range options.Orders {
		if !slices.Contains(available, o.Column) {
			if options.Distinct {
				return "", nil, errors.New("ordering a distinct page requires selecting the ordered field")
			}
			available = append(available, o.Column)
		}
		dir := " ASC"
		if o.Desc {
			dir = " DESC"
		}
		orders = append(orders, o.Column+dir)
	}
	s.WriteString("WITH matched AS MATERIALIZED (SELECT ")
	if options.Distinct {
		s.WriteString("DISTINCT ")
	}
	s.WriteString(strings.Join(available, ", ") + " FROM " + table)
	if err := s.where(table, options.Predicates); err != nil {
		return "", nil, err
	}
	order := ""
	if len(orders) > 0 {
		order = "ORDER BY " + strings.Join(orders, ", ")
	}
	// PostgreSQL resolves an unqualified composite row name as a column first.
	// Choose a relation alias that cannot collide with a projected column.
	aliasName := "gondra_page_row"
	for slices.Contains(available, `"`+aliasName+`"`) {
		aliasName += "_"
	}
	alias := `"` + aliasName + `"`
	s.WriteString("), page AS (SELECT " + alias + " AS payload, row_number() OVER (" + order + ") AS row_num FROM matched AS " + alias + " " + order)
	if options.Limit != nil {
		if *options.Limit < 0 {
			return "", nil, errors.New("limit must be nonnegative")
		}
		s.WriteString(" LIMIT " + s.bind(*options.Limit))
	}
	if options.Offset != nil {
		if *options.Offset < 0 {
			return "", nil, errors.New("offset must be nonnegative")
		}
		s.WriteString(" OFFSET " + s.bind(*options.Offset))
	}
	projections := make([]string, len(columns))
	for i, col := range columns {
		projections[i] = "(page.payload)." + col
	}
	s.WriteString(") SELECT " + strings.Join(projections, ", ") + ", page.row_num, total.n FROM (SELECT count(*) AS n FROM matched) total LEFT JOIN page ON TRUE ORDER BY page.row_num")
	return s.String(), s.args, nil
}
