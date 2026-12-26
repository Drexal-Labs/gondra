package runtime

import (
	"context"
	"fmt"
	"strconv"
	"strings"
)

// Scanner is implemented by pgx.Row and pgx.Rows.
type Scanner interface{ Scan(...any) error }

// LoadRelated joins the selected parents' keys to a target table. The ordinal
// keeps SQL equality semantics for composite, nullable, and non-comparable Go
// keys. Identifiers and type names are emitted by the compiler.
func LoadRelated[T any](ctx context.Context, executor Executor, table, projection, primary string, columns, types []string, keys [][]any, scan func(Scanner, ...any) (*T, error), link ...Relation) ([][]*T, error) {
	matches := make([][]*T, len(keys))
	if len(columns) == 0 || len(columns) != len(types) || len(columns) > 65535 {
		return nil, fmt.Errorf("invalid relation key shape")
	}
	// PostgreSQL's extended query protocol limits statements to 65,535 parameters.
	batchSize := 65535 / len(columns)
	for start := 0; start < len(keys); start += batchSize {
		batch := keys[start:min(start+batchSize, len(keys))]
		sql, args, err := relationQuery(table, projection, primary, columns, types, batch, link...)
		if err != nil {
			return nil, err
		}
		rows, err := executor.Query(ctx, sql, args...)
		if err != nil {
			return nil, Translate(err)
		}
		for rows.Next() {
			var index int
			item, err := scan(rows, &index)
			if err != nil {
				rows.Close()
				return nil, err
			}
			matches[start+index] = append(matches[start+index], item)
		}
		rows.Close()
		if err := rows.Err(); err != nil {
			return nil, Translate(err)
		}
	}
	return matches, nil
}

func relationQuery(table, projection, primary string, columns, types []string, keys [][]any, link ...Relation) (string, []any, error) {
	var sql strings.Builder
	sql.WriteString("SELECT " + projection + ", parents.i FROM " + table + " AS target")
	keyTable := "target."
	if len(link) > 0 && link[0].Join != "" {
		r := link[0]
		sql.WriteString(" JOIN " + r.Join + " AS links ON links." + r.JoinRemote + " = target." + r.Remote[0])
		keyTable = "links."
		columns = []string{r.JoinLocal}
	}
	sql.WriteString(" JOIN (VALUES ")
	args := make([]any, 0, len(keys)*len(columns))
	for index, key := range keys {
		if len(key) != len(columns) {
			return "", nil, fmt.Errorf("invalid number of relation key values")
		}
		if index != 0 {
			sql.WriteString(", ")
		}
		sql.WriteByte('(')
		for i, value := range key {
			args = append(args, value)
			sql.WriteString("$" + strconv.Itoa(len(args)) + "::" + types[i] + ", ")
		}
		sql.WriteString(strconv.Itoa(index) + ")")
	}
	sql.WriteString(") AS parents(")
	for i := range columns {
		sql.WriteString("k" + strconv.Itoa(i) + ", ")
	}
	sql.WriteString("i) ON ")
	for i, column := range columns {
		if i != 0 {
			sql.WriteString(" AND ")
		}
		sql.WriteString(keyTable + column + " = parents.k" + strconv.Itoa(i))
	}
	sql.WriteString(" ORDER BY parents.i, target." + primary)
	return sql.String(), args, nil
}
