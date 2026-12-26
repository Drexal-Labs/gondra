package integration_test

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Drexal-Labs/gondra/integration/testdb"
)

func TestCatalogMappingsAndHistoryResolution(t *testing.T) {
	binary := buildCLI(t)
	dsn, pool := testdb.Start(t, "")
	dir := t.TempDir()
	src := `model User { id Int @id @map("ID") handle String @unique profile Profile? groups Group[] @@map("App Users") }
        model Profile { id Int @id userId Int @unique user User @relation(fields:[userId],references:[id]) }
        model Group { name String @id users User[] }
        model Membership { userId Int @map("User Id") groupId Int active Boolean @@id([userId,groupId]) @@index([groupId],where:active) @@map("Memberships USING ledger") }`
	write := func(src string) {
		t.Helper()
		if err := os.WriteFile(filepath.Join(dir, "schema.gondra"), []byte(src), 0600); err != nil {
			t.Fatal(err)
		}
	}
	run := func(wantSuccess bool, args ...string) string {
		t.Helper()
		cmd := exec.CommandContext(t.Context(), binary, args...)
		cmd.Dir = dir
		cmd.Env = append(os.Environ(), "DATABASE_URL="+dsn)
		out, err := cmd.CombinedOutput()
		if (err == nil) != wantSuccess {
			t.Fatalf("%v: %v, %s", args, err, out)
		}
		return string(out)
	}
	write(src)
	run(true, "migrate", "dev", "--name", "initial")
	if _, err := pool.Exec(t.Context(), `INSERT INTO "App Users"("ID",handle) VALUES (1,'user');
        INSERT INTO "group"(name) VALUES ('group');
        INSERT INTO gondra_group_users_user_groups_link (a,b) VALUES ('group',1);
        DELETE FROM "group" WHERE name='group'`); err != nil {
		t.Fatal(err)
	}
	var associations int
	if err := pool.QueryRow(t.Context(), `SELECT count(*) FROM gondra_group_users_user_groups_link`).Scan(&associations); err != nil || associations != 0 {
		t.Fatalf("junction rows surviving endpoint delete: %d, %v", associations, err)
	}
	if out := run(true, "migrate", "history"); !strings.Contains(out, "000001_initial") {
		t.Fatal(out)
	}
	pulled := run(true, "db", "pull")
	for _, marker := range []string{`@@map("App Users")`, `@map("ID")`, "@@id([", ", where: active)", "Profile?"} {
		if !strings.Contains(pulled, marker) {
			t.Fatalf("missing %s in %s", marker, pulled)
		}
	}
	run(true, "db", "pull", "--out", "pulled.gondra")
	run(true, "validate", "pulled.gondra")
	changed := strings.Replace(src, "handle String @unique", "handle String @unique nick String?", 1)
	write(changed)
	if diff := run(true, "migrate", "diff", "--from", "history", "--to", "schema"); !strings.Contains(diff, "ADD COLUMN") {
		t.Fatal(diff)
	}
	run(true, "migrate", "dev", "--name", "nick")
	run(false, "migrate", "resolve", "--rolled-back", "000002_nick")
	if _, err := pool.Exec(t.Context(), `ALTER TABLE "App Users" DROP COLUMN nick`); err != nil {
		t.Fatal(err)
	}
	run(true, "migrate", "resolve", "--rolled-back", "000002_nick")
	run(false, "migrate", "resolve", "--applied", "000002_nick")
	if _, err := pool.Exec(t.Context(), `ALTER TABLE "App Users" ADD COLUMN nick text`); err != nil {
		t.Fatal(err)
	}
	run(true, "migrate", "resolve", "--applied", "000002_nick")
	if diff := run(true, "migrate", "diff", "--from", "database", "--to", "history"); !strings.Contains(diff, "up to date") {
		t.Fatal(diff)
	}
	run(false, "migrate", "rollback", "000001_initial", "--allow-destructive")
	run(false, "migrate", "rollback", "000002_nick")
	run(true, "migrate", "rollback", "000002_nick", "--allow-destructive")
	if out := run(true, "migrate", "status"); !strings.Contains(out, "pending 000002_nick") {
		t.Fatal(out)
	}
	if _, err := os.Stat(filepath.Join(dir, "migrations", "000002_nick", "migration.sql")); err != nil {
		t.Fatal(err)
	}
	run(true, "migrate", "deploy")
	write(src)
	run(true, "migrate", "dev", "--name", "remove_nick", "--allow-destructive")
	if out := run(false, "migrate", "rollback", "000003_remove_nick", "--allow-destructive"); !strings.Contains(out, "did not remove data") {
		t.Fatal(out)
	}

}
