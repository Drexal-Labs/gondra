package integration_test

import (
	"archive/zip"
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

// A local Go module proxy exercises real module resolution and checksum handling
// without depending on a live registry, developer caches or proxy credentials.
func TestCLIPackageLifecycle(t *testing.T) {
	bin := buildCLI(t)
	tmp := t.TempDir()
	proxy := filepath.Join(tmp, "proxy")
	const module = "example.com/greet"
	write := func(path, data string) {
		t.Helper()
		if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(data), 0644); err != nil {
			t.Fatal(err)
		}
	}
	publish := func(version string) {
		t.Helper()
		dir := filepath.Join(proxy, module, "@v")
		gomod := "module " + module + "\n\ngo 1.25\n"
		write(filepath.Join(dir, version+".mod"), gomod)
		write(filepath.Join(dir, version+".info"), `{"Version":"`+version+`","Time":"2025-01-01T00:00:00Z"}`)
		var archive bytes.Buffer
		z := zip.NewWriter(&archive)
		for name, contents := range map[string]string{"go.mod": gomod, "greet.go": "package greet\n"} {
			entry, err := z.Create(module + "@" + version + "/" + name)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := entry.Write([]byte(contents)); err != nil {
				t.Fatal(err)
			}
		}
		if err := z.Close(); err != nil {
			t.Fatal(err)
		}
		write(filepath.Join(dir, version+".zip"), archive.String())
	}
	publish("v1.0.0")
	publish("v1.1.0")
	write(filepath.Join(proxy, module, "@v", "list"), "v1.0.0\nv1.1.0\n")
	dir := filepath.Join(tmp, "project with spaces")
	write(filepath.Join(dir, "go.mod"), "module example.com/app\n\ngo 1.25\n")
	write(filepath.Join(dir, "main.go"), "package main\nimport _ \"example.com/greet\"\nfunc main() {}\n")
	proxyPath := filepath.ToSlash(proxy)
	if !strings.HasPrefix(proxyPath, "/") {
		proxyPath = "/" + proxyPath
	}
	env := append(os.Environ(), "GOPROXY="+(&url.URL{Scheme: "file", Path: proxyPath}).String(), "GOSUMDB=off",
		"GOMODCACHE="+filepath.Join(tmp, "modcache"), "GOFLAGS=-modcacherw", "GOWORK=off", "GOTOOLCHAIN=local")
	run := func(success bool, args ...string) string {
		t.Helper()
		cmd := exec.CommandContext(t.Context(), bin, append([]string{"--json"}, args...)...)
		cmd.Dir, cmd.Env = dir, env
		out, err := cmd.Output()
		if (err == nil) != success || !json.Valid(out) {
			t.Fatalf("%v: %v, %s", args, err, out)
		}
		return string(out)
	}
	read := func(filename string) string {
		t.Helper()
		b, err := os.ReadFile(filepath.Join(dir, filename))
		if err != nil {
			t.Fatal(err)
		}
		return string(b)
	}
	run(true, "add", module+"@v1.0.0")
	run(true, "install", "--tidy")
	if !strings.Contains(read("go.sum"), module+" v1.0.0 h1:") {
		t.Fatal("Go did not record archive checksum")
	}
	if !strings.Contains(run(true, "list"), "v1.0.0") {
		t.Fatal("missing installed module")
	}
	mod, sum := read("go.mod"), read("go.sum")
	run(false, "update", module+"@v9.9.9")
	if read("go.mod") != mod || read("go.sum") != sum {
		t.Fatal("failed update changed module files")
	}
	run(true, "update")
	if !strings.Contains(read("go.mod"), module+" v1.1.0") {
		t.Fatal("direct requirement was not updated")
	}
	write(filepath.Join(dir, "main.go"), "package main\nfunc main() {}\n")
	run(true, "remove", module)
	if strings.Contains(read("go.mod"), module) {
		t.Fatal("dependency remains")
	}
	run(false, "remove", module)
	run(false, "add", "./...")
	run(false, "update", "--cli", module)
}

func TestCLIDatabaseWorkflows(t *testing.T) {
	bin := buildCLI(t)
	dsn, _ := testdb.Start(t, "")
	dir := t.TempDir()
	cmd := func(args ...string) (string, error) {
		c := exec.CommandContext(t.Context(), bin, append([]string{"--non-interactive", "--json"}, args...)...)
		c.Dir = dir
		c.Env = append(os.Environ(), "DATABASE_URL="+dsn)
		out, err := c.CombinedOutput()
		return string(out), err
	}
	run := func(args ...string) string {
		t.Helper()
		out, err := cmd(args...)
		if err != nil || !json.Valid([]byte(out)) {
			t.Fatalf("%v: %v, %s", args, err, out)
		}
		return out
	}
	run("init", "--module", "example.com/smoke")
	run("doctor", "--database")
	run("dev", "--once")
	run("migrate", "dev", "--name", "initial")
	if !strings.Contains(run("db", "inspect"), "\"email\"") {
		t.Fatal("introspection omitted user email")
	}
	if !strings.Contains(run("db", "connect", "--command", "SELECT 'connected' AS status"), "connected") {
		t.Fatal("connection failed")
	}
	if out, err := cmd("db", "reset"); err == nil || !strings.Contains(out, "--force") {
		t.Fatalf("reset confirmation: %s", out)
	}
	run("db", "reset", "--force")
}

func TestCLIConcurrentModuleChangesAndWorkspaceListing(t *testing.T) {
	bin := buildCLI(t)
	root := t.TempDir()
	app := filepath.Join(root, "app")
	write := func(dir, name, content string) {
		t.Helper()
		if err := os.MkdirAll(dir, 0755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(dir, name), []byte(content), 0644); err != nil {
			t.Fatal(err)
		}
	}
	for _, name := range []string{"first", "second", "workspace"} {
		dir := filepath.Join(root, name)
		write(dir, "go.mod", "module example.com/"+name+"\n\ngo 1.25\n")
		write(dir, name+".go", "package "+name+"\n")
	}
	write(app, "go.mod", "module example.com/app\n\ngo 1.25\nreplace example.com/first => ../first\nreplace example.com/second => ../second\n")
	write(app, "main.go", "package main\nfunc main() {}\n")
	env := append(os.Environ(), "GOWORK=off", "GOPROXY=off", "GOTOOLCHAIN=local")
	run := func(args ...string) ([]byte, error) {
		cmd := exec.CommandContext(t.Context(), bin, args...)
		cmd.Dir, cmd.Env = app, env
		return cmd.CombinedOutput()
	}
	type result struct {
		output []byte
		err    error
	}
	results := make(chan result, 2)
	for _, name := range []string{"first", "second"} {
		go func() { out, err := run("add", "example.com/"+name+"@v1.0.0"); results <- result{out, err} }()
	}
	for range 2 {
		r := <-results
		if r.err != nil {
			t.Fatalf("%v: %s", r.err, r.output)
		}
	}
	if graph, err := run("list"); err != nil || !strings.Contains(string(graph), "../first") || !strings.Contains(string(graph), "../second") {
		t.Fatalf("lost module change: %v %s", err, graph)
	}
	workfile := filepath.Join(root, "go.work")
	write(root, "go.work", "go 1.25\nuse (\n ./app\n ./workspace\n)\n")
	env = append(env, "GOWORK="+workfile)
	if graph, err := run("list"); err != nil || !strings.Contains(string(graph), "example.com/workspace") {
		t.Fatalf("workspace missing: %v %s", err, graph)
	}
}
