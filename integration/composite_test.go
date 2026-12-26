package integration_test

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/Drexal-Labs/gondra/integration/testdb"
)

// Compile the fixture's real generated API to exercise schemas beyond the checked-in examples.
func TestGeneratedCompositeSchema(t *testing.T) {
	fixture := filepath.Join("testdata", "composite")
	out := t.TempDir()
	generate := exec.CommandContext(t.Context(), buildCLI(t), "generate", "--schema", filepath.Join(fixture, "schema.gondra"), "--out", out)
	if output, err := generate.CombinedOutput(); err != nil {
		t.Fatalf("generate composite client: %v\n%s", err, output)
	}
	url, _ := testdb.Start(t, filepath.Join(out, "schema.sql"))
	testFile := filepath.Join(out, "client_test.go")
	source, err := os.ReadFile(filepath.Join(fixture, "client_test.go"))
	if err != nil {
		t.Fatal(err)
	}
	if err = os.WriteFile(testFile, source, 0600); err != nil {
		t.Fatal(err)
	}
	cmd := exec.CommandContext(t.Context(), "go", "test", "-count=1", filepath.Join(out, "client.go"), testFile)
	cmd.Env = append(os.Environ(), "DATABASE_URL="+url)
	if output, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("generated composite client: %v\n%s", err, output)
	}
}
