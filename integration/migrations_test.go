package integration_test

import (
	"bytes"
	"encoding/json"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Drexal-Labs/gondra/integration/testdb"
)

func buildCLI(t *testing.T) string {
	t.Helper()
	cmd := exec.Command("cargo", "build", "--locked", "--bin", "gondra", "--message-format=json")
	cmd.Stderr = os.Stderr
	out, err := cmd.Output()
	if err != nil {
		t.Fatal(err)
	}
	decoder := json.NewDecoder(bytes.NewReader(out))
	for decoder.More() {
		var msg struct {
			Executable string
			Target     struct{ Name string }
		}
		if err := decoder.Decode(&msg); err != nil {
			t.Fatal(err)
		}
		if msg.Executable != "" && msg.Target.Name == "gondra" {
			return msg.Executable
		}
	}
	t.Fatal("cargo did not report a gondra executable")
	return ""
}

func TestMigrationLifecycle(t *testing.T) {
	bin := buildCLI(t)
	dsn, pool := testdb.Start(t, "")
	dir := t.TempDir()
	base := "model User { id UUID @id @default(uuid()) email String @unique }"
	writeSchema := func(source string) {
		t.Helper()
		if err := os.WriteFile(filepath.Join(dir, "schema.gondra"), []byte(source), 0600); err != nil {
			t.Fatal(err)
		}
	}
	invoke := func(url string, args ...string) (string, error) {
		cmd := exec.CommandContext(t.Context(), bin, args...)
		cmd.Dir = dir
		cmd.Env = append(os.Environ(), "DATABASE_URL="+url)
		out, err := cmd.CombinedOutput()
		return string(out), err
	}
	check := func(ok bool, contains string, args ...string) {
		t.Helper()
		out, err := invoke(dsn, args...)
		if (err == nil) != ok || !strings.Contains(out, contains) {
			t.Fatalf("%v: err=%v output=%s", args, err, out)
		}
	}
	writeSchema(base)
	check(true, "No migrations", "migrate", "status")
	check(true, "CREATE TABLE", "migrate", "diff")
	check(true, "Created and applied", "migrate", "dev", "--name", "initial")
	check(true, "applied 000001_initial", "migrate", "status")
	if _, err := pool.Exec(t.Context(), `INSERT INTO "user"(email) VALUES('test@example.com')`); err != nil {
		t.Fatal(err)
	}
	writeSchema(strings.Replace(base, "email String", "name String? email String", 1))
	check(true, "ADD COLUMN", "db", "push", "--preview")
	check(true, "000002_add_name", "migrate", "dev", "--name", "add_name")
	var rows int
	if err := pool.QueryRow(t.Context(), `SELECT count(*) FROM "user" WHERE email='test@example.com' AND name IS NULL`).Scan(&rows); err != nil || rows != 1 {
		t.Fatalf("migration lost row: %d %v", rows, err)
	}
	check(true, "", "db", "pull", "--out", "pulled.gondra")
	check(true, "Validated", "validate", "--schema", "pulled.gondra")
	writeSchema(base)
	check(false, "--allow-destructive", "migrate", "dev")
	check(true, "DROP COLUMN", "migrate", "diff")
	check(true, "Created and applied", "migrate", "dev", "--name", "remove_name", "--allow-destructive")

	if _, err := pool.Exec(t.Context(), "CREATE SCHEMA deployment"); err != nil {
		t.Fatal(err)
	}
	second, err := url.Parse(dsn)
	if err != nil {
		t.Fatal(err)
	}
	query := second.Query()
	query.Set("options", "-csearch_path=deployment")
	second.RawQuery = query.Encode()
	// Both processes contend for the same history lock. Exactly one records each version.
	results := make(chan error, 2)
	for range 2 {
		go func() {
			out, err := invoke(second.String(), "migrate", "deploy", "--allow-destructive")
			if err != nil {
				t.Log(out)
			}
			results <- err
		}()
	}
	for range 2 {
		if err := <-results; err != nil {
			t.Fatal(err)
		}
	}
	if err := pool.QueryRow(t.Context(), "SELECT count(*) FROM deployment._gondra_migrations").Scan(&rows); err != nil || rows != 3 {
		t.Fatalf("deployment history: %d %v", rows, err)
	}

	if _, err := pool.Exec(t.Context(), `ALTER TABLE "user" ADD COLUMN external_change integer`); err != nil {
		t.Fatal(err)
	}
	check(false, "schema drift", "migrate", "status")
	if _, err := pool.Exec(t.Context(), `ALTER TABLE "user" DROP COLUMN external_change`); err != nil {
		t.Fatal(err)
	}
	migration := filepath.Join(dir, "migrations", "000001_initial", "migration.sql")
	original, err := os.ReadFile(migration)
	if err != nil {
		t.Fatal(err)
	}
	if err = os.WriteFile(migration, append(append([]byte{}, original...), []byte("-- changed\n")...), 0600); err != nil {
		t.Fatal(err)
	}
	check(false, "checksum mismatch", "migrate", "deploy")
	if err = os.WriteFile(migration, original, 0600); err != nil {
		t.Fatal(err)
	}
	check(false, "--force", "migrate", "reset")
	check(true, "Reset database", "migrate", "reset", "--force")
	if err := pool.QueryRow(t.Context(), `SELECT count(*) FROM "user"`).Scan(&rows); err != nil || rows != 0 {
		t.Fatalf("reset: %d %v", rows, err)
	}
	// A rejected DDL operation must roll back both any preceding statements and
	// the history entry. Applying the pending file after fixing the data retries it.
	if _, err := pool.Exec(t.Context(), `INSERT INTO "user"(email) VALUES('retry@example.com')`); err != nil {
		t.Fatal(err)
	}
	writeSchema(strings.Replace(base, "email String", "first String? requiredValue String email String", 1))
	check(false, "contains null values", "migrate", "dev", "--name", "require_value")
	check(true, "pending 000004_require_value", "migrate", "status")
	if err := pool.QueryRow(t.Context(), `SELECT count(*) FROM information_schema.columns WHERE table_schema='public' AND table_name='user' AND column_name IN ('first','required_value')`).Scan(&rows); err != nil || rows != 0 {
		t.Fatalf("DDL rollback: %d %v", rows, err)
	}
	if _, err := pool.Exec(t.Context(), `DELETE FROM "user" WHERE email='retry@example.com'`); err != nil {
		t.Fatal(err)
	}
	check(true, "Applied 1 pending", "migrate", "deploy")
	// Adding an enum label and using it in a later migration requires a commit
	// between migrations, including when a fresh deployment runs both together.
	enumSchema := "enum Role { READER } model Account { id Int @id role Role @default(READER) }"
	writeSchema(enumSchema)
	check(true, "Created and applied", "migrate", "dev", "--name", "account", "--allow-destructive")
	writeSchema(strings.Replace(enumSchema, "{ READER }", "{ READER EDITOR }", 1))
	check(true, "Created and applied", "migrate", "dev", "--name", "editor")
	writeSchema(strings.Replace(strings.Replace(enumSchema, "{ READER }", "{ READER EDITOR }", 1), "@default(READER)", "@default(EDITOR)", 1))
	check(true, "Created and applied", "migrate", "dev", "--name", "editor_default")
	if out, err := invoke(second.String(), "migrate", "deploy", "--allow-destructive"); err != nil {
		t.Fatalf("deploy enum history: %s %v", out, err)
	}
	check(true, "EDITOR", "db", "pull")

}
