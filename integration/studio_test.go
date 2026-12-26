package integration_test

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"

	"github.com/Drexal-Labs/gondra/integration/testdb"
)

type studioSession struct{ origin, token string }

func startStudio(t *testing.T, bin, dsn string, write bool) studioSession {
	t.Helper()
	ctx, cancel := context.WithCancel(t.Context())
	args := []string{"--json", "studio", "--port", "0"}
	if write {
		args = append(args, "--write")
	}
	cmd := exec.CommandContext(ctx, bin, args...)
	cmd.Env = append(os.Environ(), "DATABASE_URL="+dsn)
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	cmd.Stderr = os.Stderr
	if err := cmd.Start(); err != nil {
		cancel()
		t.Fatal(err)
	}
	t.Cleanup(func() { cancel(); _ = cmd.Wait() })
	type event struct{ Data struct{ URL string } }
	var start event
	if err = json.NewDecoder(bufio.NewReader(stdout)).Decode(&start); err != nil {
		t.Fatal(err)
	}
	u, err := url.Parse(start.Data.URL)
	if err != nil {
		t.Fatal(err)
	}
	token := strings.TrimPrefix(u.Fragment, "session=")
	if token == "" || u.Hostname() != "127.0.0.1" {
		t.Fatal("invalid Studio session")
	}
	return studioSession{"http://" + u.Host, token}
}

func (s studioSession) call(t *testing.T, status int, args map[string]any) json.RawMessage {
	t.Helper()
	body, err := json.Marshal(args)
	if err != nil {
		t.Fatal(err)
	}
	req, err := http.NewRequestWithContext(t.Context(), "POST", s.origin+"/api", bytes.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Authorization", "Bearer "+s.token)
	req.Header.Set("Origin", s.origin)
	res, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer res.Body.Close()
	data, err := io.ReadAll(res.Body)
	if err != nil {
		t.Fatal(err)
	}
	if res.StatusCode != status {
		t.Fatalf("%v: got HTTP %d, expected %d: %s", args["op"], res.StatusCode, status, data)
	}
	return data
}

func TestStudioAndSeed(t *testing.T) {
	bin := buildCLI(t)
	dsn, pool := testdb.Start(t, "")
	run := func(args ...string) {
		t.Helper()
		cmd := exec.CommandContext(t.Context(), bin, append([]string{"--config", "../examples/basic/gondra.toml", "--json"}, args...)...)
		cmd.Env = append(os.Environ(), "DATABASE_URL="+dsn)
		out, err := cmd.Output()
		if err != nil {
			t.Fatalf("%v failed: %s %v", args, out, err)
		}
		if !json.Valid(out) {
			t.Fatalf("invalid JSON output: %s", out)
		}
	}
	run("migrate", "deploy")
	run("db", "seed")
	run("db", "seed")
	var n int
	if err := pool.QueryRow(t.Context(), `SELECT count(*) FROM "user" WHERE email='seed@example.com'`).Scan(&n); err != nil || n != 1 {
		t.Fatalf("repeat seed: %d %v", n, err)
	}
	run("migrate", "reset", "--force", "--seed")
	ro := startStudio(t, bin, dsn, false)
	wrong := studioSession{ro.origin, "unknown"}
	wrong.call(t, 401, map[string]any{"op": "catalog"})
	ro.call(t, 403, map[string]any{"op": "delete", "table": "user"})
	ro.call(t, 200, map[string]any{"op": "activity"})
	ro.call(t, 200, map[string]any{"op": "migrations"})
	session := startStudio(t, bin, dsn, true)
	catalog := session.call(t, 200, map[string]any{"op": "catalog"})
	if !bytes.Contains(catalog, []byte("user_email_key")) {
		t.Fatalf("catalog omitted actual index: %s", catalog)
	}
	get := func() (string, string, string) {
		t.Helper()
		var result struct {
			Rows []struct {
				Version string
				Values  map[string]*string
			}
		}
		data := session.call(t, 200, map[string]any{"op": "rows", "table": "user", "sort": "email", "filter": "email", "value": "seed@example.com", "search": "example"})
		if err := json.Unmarshal(data, &result); err != nil || len(result.Rows) != 1 {
			t.Fatalf("rows: %s %v", data, err)
		}
		return result.Rows[0].Version, *result.Rows[0].Values["id"], *result.Rows[0].Values["name"]
	}
	version, id, _ := get()
	update := map[string]any{"op": "update", "table": "user", "key": map[string]string{"id": id}, "version": version, "changes": map[string]string{"name": "Edited in Studio"}}
	session.call(t, 200, update)
	session.call(t, 409, update)
	version, _, name := get()
	if name != "Edited in Studio" {
		t.Fatal("edit was not persisted")
	}
	remove := map[string]any{"op": "delete", "table": "user", "key": map[string]string{"id": id}, "version": version}
	session.call(t, 400, remove)
	remove["confirm"] = "user"
	session.call(t, 200, remove)
	if err := pool.QueryRow(t.Context(), `SELECT count(*) FROM "user"`).Scan(&n); err != nil || n != 0 {
		t.Fatal(n, err)
	}
	client := http.Client{Timeout: 5 * time.Second}
	res, err := client.Get(session.origin + "/")
	if err != nil {
		t.Fatal(err)
	}
	defer res.Body.Close()
	if res.StatusCode != 200 || res.Header.Get("Content-Security-Policy") == "" {
		t.Fatal("missing Studio shell or security headers")
	}
}
