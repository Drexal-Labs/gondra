package integration_test

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Drexal-Labs/gondra/integration/testdb"
)

func TestInitializedGoProjectRunsAndSeedsPostgres(t *testing.T) {
	bin := buildCLI(t)
	dsn, pool := testdb.Start(t, "")
	root := t.TempDir()
	repo, err := filepath.Abs("..")
	if err != nil {
		t.Fatal(err)
	}
	run := func(cwd, name string, args ...string) string {
		t.Helper()
		cmd := exec.CommandContext(t.Context(), name, args...)
		cmd.Dir = cwd
		cmd.Env = append(os.Environ(), "GOWORK=off", "DATABASE_URL="+dsn)
		out, err := cmd.CombinedOutput()
		if err != nil {
			t.Fatalf("%s %v: %v\n%s", filepath.Base(name), args, err, out)
		}
		return string(out)
	}
	run(root, bin, "--non-interactive", "init", "project with spaces", "--module", "example.com/notes")
	app := filepath.Join(root, "project with spaces")
	// Exercise the runtime at this exact revision through Go's official module replacement.
	run(app, "go", "mod", "edit", "-replace=github.com/Drexal-Labs/gondra="+repo)
	run(app, bin, "install", "--tidy")
	run(app, bin, "migrate", "dev", "--name", "initial")
	if out := run(app, "go", "run", "./cmd/example"); !strings.Contains(out, "Connected to gondra") {
		t.Fatal(out)
	}
	run(app, bin, "db", "seed")
	run(app, bin, "db", "seed")
	var count int
	if err := pool.QueryRow(t.Context(), `SELECT count(*) FROM "user" WHERE email=$1`, "seed@example.com").Scan(&count); err != nil || count != 1 {
		t.Fatalf("seed count %d, %v", count, err)
	}
}
