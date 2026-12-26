package runtime

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestConfigurationPrecedence(t *testing.T) {
	path := filepath.Join(t.TempDir(), "gondra.toml")
	if err := os.WriteFile(path, []byte(`[database]
url = "${MISSING_BASE_URL}"
[logging]
queries=true
slow_query_ms=100
[pool]
max_conns=9
[environments.test.database]
url="${GONDRA_TEST_URL}"
[environments.test.logging]
slow_query_ms="${GONDRA_TEST_MS}"
[environments.test.pool]
min_conns=2`), 0600); err != nil {
		t.Fatal(err)
	}
	t.Setenv("GONDRA_CONFIG", path)
	t.Setenv("GONDRA_ENV", "test")
	t.Setenv("TEST_DATABASE_URL", "")
	t.Setenv("GONDRA_TEST_URL", "postgres://localhost/test")
	t.Setenv("GONDRA_TEST_MS", "25")
	t.Setenv("GONDRA_POOL_MAX_CONNS", "5")
	t.Setenv("GONDRA_QUERY_LOG", "false")
	url, opt, err := ConnectionSettings("TEST_DATABASE_URL", "", nil)
	if err != nil || url != "postgres://localhost/test" || opt.Debug || opt.SlowQuery != 25*time.Millisecond || opt.MaxConns != 5 || opt.MinConns != 2 {
		t.Fatalf("resolved %q %+v %v", url, opt, err)
	}
	t.Setenv("TEST_DATABASE_URL", "postgres://override/test")
	url, _, err = ConnectionSettings("TEST_DATABASE_URL", "", nil)
	if err != nil || url != "postgres://override/test" {
		t.Fatalf("datasource override: %s %v", url, err)
	}
	url, opt, err = ConnectionSettings("TEST_DATABASE_URL", "postgres://explicit/test", &Options{})
	if err != nil || url != "postgres://explicit/test" || opt.MaxConns != 0 {
		t.Fatalf("explicit opts: %s %+v %v", url, opt, err)
	}
	t.Setenv("GONDRA_POOL_MAX_CONNS", "secret-value")
	_, _, err = ConnectionSettings("TEST_DATABASE_URL", "", nil)
	if err == nil || strings.Contains(err.Error(), "secret-value") {
		t.Fatalf("unsafe configuration error: %v", err)
	}
}

func TestConfigMalformedDoesNotEchoContents(t *testing.T) {
	path := filepath.Join(t.TempDir(), "gondra.toml")
	if err := os.WriteFile(path, []byte("[database]\nurl = 'private-value\n"), 0600); err != nil {
		t.Fatal(err)
	}
	t.Setenv("GONDRA_CONFIG", path)
	_, _, err := ConnectionSettings("DATABASE_URL", "postgres://localhost", nil)
	if err == nil || strings.Contains(err.Error(), "private-value") {
		t.Fatalf("unexpected error: %v", err)
	}
}

func TestRuntimeReadsExtendedProjectConfiguration(t *testing.T) {
	file := filepath.Join(t.TempDir(), "gondra.toml")
	data := `[project]
name="sample"
[compiler]
gofmt="gofmt"
[studio]
port=5805
[plugins]
cache="cache"
[database]
provider="postgresql"
url="postgres://example.invalid/sample"
[environments.test.database]
provider="${GONDRA_TEST_PROVIDER}"
`
	if err := os.WriteFile(file, []byte(data), 0600); err != nil {
		t.Fatal(err)
	}
	t.Setenv("GONDRA_CONFIG", file)
	t.Setenv("GONDRA_ENV", "test")
	t.Setenv("GONDRA_TEST_PROVIDER", "postgresql")
	if url, _, err := ConnectionSettings("UNSET_GONDRA_TEST_DSN", "", nil); err != nil || url != "postgres://example.invalid/sample" {
		t.Fatalf("%q %v", url, err)
	}
	t.Setenv("GONDRA_TEST_PROVIDER", "sqlite")
	if _, _, err := ConnectionSettings("UNSET_GONDRA_TEST_DSN", "", nil); err == nil {
		t.Fatal("accepted unsupported provider")
	}
	t.Setenv("GONDRA_ENV", "typo")
	if _, _, err := ConnectionSettings("UNSET_GONDRA_TEST_DSN", "", nil); err == nil {
		t.Fatal("accepted unknown environment")
	}
}
