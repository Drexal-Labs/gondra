package runtime

import (
	"reflect"
	"testing"
)

func TestSelectBinding(t *testing.T) {
	limit, offset := 5, 10
	q := Query{Predicates: []Predicate{{`"name"`, "IS NULL", nil}, {`"id"`, "IN", []int{2, 3}}}, Orders: []Order{{`"id"`, true}}, Limit: &limit, Offset: &offset}
	sql, args, err := Select(`"items"`, `"id"`, q)
	if err != nil || sql != `SELECT "id" FROM "items" WHERE "name" IS NULL AND "id" = ANY($1) ORDER BY "id" DESC LIMIT $2 OFFSET $3` || !reflect.DeepEqual(args, []any{[]int{2, 3}, 5, 10}) {
		t.Fatalf("Select = %q, %#v, %v", sql, args, err)
	}
	limit = -1
	if _, _, err := Select(`"items"`, `"id"`, q); err == nil {
		t.Fatal("accepted negative limit")
	}
	if _, _, err := Select(`"items"`, `"id"`, Query{Predicates: []Predicate{{Op: "unknown"}}}); err == nil {
		t.Fatal("accepted unknown operator")
	}
}

func TestMutationBinding(t *testing.T) {
	filters := []Predicate{{`"id"`, "=", 11}}
	sql, args, err := Update(`"items"`, `"id"`, []string{`"value"`}, []any{"hello"}, filters)
	if err != nil || sql != `UPDATE "items" SET "value" = $1 WHERE "id" = $2 RETURNING "id"` || !reflect.DeepEqual(args, []any{"hello", 11}) {
		t.Fatalf("Update = %q, %#v, %v", sql, args, err)
	}
	sql, args, err = Delete(`"items"`, "", filters)
	if err != nil || sql != `DELETE FROM "items" WHERE "id" = $1` || !reflect.DeepEqual(args, []any{11}) {
		t.Fatalf("Delete = %q, %#v, %v", sql, args, err)
	}
	sql, err = Upsert(`"items"`, `"id"`, []string{`"id"`}, []string{`"id"`, `"value"`})
	if err != nil || sql != `INSERT INTO "items" ("id", "value") VALUES ($1, $2) ON CONFLICT ("id") DO UPDATE SET "value" = EXCLUDED."value" RETURNING "id"` {
		t.Fatalf("Upsert = %q, %v", sql, err)
	}
}

func TestCompositeUpsert(t *testing.T) {
	keys := []string{`"owner"`, `"slug"`}
	columns := []string{`"value"`, `"slug"`, `"owner"`}
	sql, err := Upsert(`"items"`, `"id"`, keys, columns)
	want := `INSERT INTO "items" ("value", "slug", "owner") VALUES ($1, $2, $3) ON CONFLICT ("owner", "slug") DO UPDATE SET "value" = EXCLUDED."value" RETURNING "id"`
	if err != nil || sql != want {
		t.Fatalf("composite upsert = %s, %v", sql, err)
	}
	if _, err := Upsert(`"items"`, `"id"`, keys, columns[:2]); err == nil {
		t.Fatal("accepted incomplete conflict key")
	}
}
