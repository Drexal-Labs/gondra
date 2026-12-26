package integration_test

import (
	"context"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"

	"github.com/Drexal-Labs/gondra/examples/basic/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
)

// A lock on the second table pauses the migration after the first ALTER TABLE.
// This verifies filesystem recovery and PostgreSQL rollback at a real DDL boundary.
func TestInterruptedMigrationRetry(t *testing.T) {
	bin := buildCLI(t)
	dsn, pool := testdb.Start(t, "")
	dir := t.TempDir()
	u, err := url.Parse(dsn)
	if err != nil {
		t.Fatal(err)
	}
	q := u.Query()
	q.Set("application_name", "gondra_recovery_test")
	u.RawQuery = q.Encode()
	ctx, cancel := context.WithTimeout(t.Context(), 60*time.Second)
	defer cancel()
	cmd := func(args ...string) *exec.Cmd {
		c := exec.CommandContext(ctx, bin, args...)
		c.Dir = dir
		c.Env = append(os.Environ(), "DATABASE_URL="+u.String())
		return c
	}
	write := func(text string) {
		t.Helper()
		if e := os.WriteFile(filepath.Join(dir, "schema.gondra"), []byte(text), 0600); e != nil {
			t.Fatal(e)
		}
	}
	write("model First { id Int @id } model Last { id Int @id }")
	if out, e := cmd("migrate", "dev", "--name", "base").CombinedOutput(); e != nil {
		t.Fatalf("base: %s %v", out, e)
	}
	if _, e := pool.Exec(ctx, `INSERT INTO "first"(id) VALUES(1)`); e != nil {
		t.Fatal(e)
	}
	write("model First { id Int @id label String? } model Last { id Int @id label String? }")
	for _, mode := range []string{"cli_terminated", "connection_terminated"} {
		t.Run(mode, func(t *testing.T) {
			hold, e := pool.Begin(ctx)
			if e != nil {
				t.Fatal(e)
			}
			defer hold.Rollback(context.Background())
			if _, e = hold.Exec(ctx, `LOCK TABLE "last" IN ACCESS SHARE MODE`); e != nil {
				t.Fatal(e)
			}
			args := []string{"migrate", "deploy"}
			if mode == "cli_terminated" {
				args = []string{"migrate", "dev", "--name", "labels"}
			}
			proc := cmd(args...)
			if e = proc.Start(); e != nil {
				t.Fatal(e)
			}
			exited := make(chan error, 1)
			go func() { exited <- proc.Wait() }()
			defer proc.Process.Kill()
			deadline := time.NewTimer(15 * time.Second)
			defer deadline.Stop()
			tick := time.NewTicker(20 * time.Millisecond)
			defer tick.Stop()
			var pid int
			for pid == 0 {
				select {
				case e := <-exited:
					t.Fatalf("migration exited before lock: %v", e)
				case <-deadline.C:
					t.Fatal("migration did not reach its second ALTER TABLE")
				case <-tick.C:
					e = pool.QueryRow(ctx, `SELECT COALESCE(max(a.pid),0) FROM pg_stat_activity a JOIN pg_locks l ON l.pid=a.pid WHERE a.application_name='gondra_recovery_test' AND l.relation='last'::regclass AND l.mode='AccessExclusiveLock' AND NOT l.granted`).Scan(&pid)
					if e != nil {
						t.Fatal(e)
					}
				}
			}
			if mode == "cli_terminated" {
				if e = proc.Process.Kill(); e != nil {
					t.Fatal(e)
				}
			} else {
				var terminated bool
				if e = pool.QueryRow(ctx, "SELECT pg_terminate_backend($1)", pid).Scan(&terminated); e != nil || !terminated {
					t.Fatalf("terminate: %t %v", terminated, e)
				}
			}
			if e = hold.Rollback(ctx); e != nil {
				t.Fatal(e)
			}
			if e = <-exited; e == nil {
				t.Fatal("interrupted migration exited successfully")
			}
			// A new CLI invocation obtains the previous session's advisory lock.
			if out, e := cmd("migrate", "status").CombinedOutput(); e != nil {
				t.Fatalf("recover migration status: %s %v", out, e)
			}
			var columns, history, kept int
			if e = pool.QueryRow(ctx, `SELECT (SELECT count(*) FROM information_schema.columns WHERE table_schema='public' AND table_name IN ('first','last') AND column_name='label'),(SELECT count(*) FROM _gondra_migrations),(SELECT count(*) FROM "first" WHERE id=1)`).Scan(&columns, &history, &kept); e != nil || columns != 0 || history != 1 || kept != 1 {
				t.Fatalf("after interruption: columns=%d history=%d data=%d err=%v", columns, history, kept, e)
			}
		})
		if t.Failed() {
			return
		}
	}
	for range 2 {
		if out, e := cmd("migrate", "deploy").CombinedOutput(); e != nil {
			t.Fatalf("retry: %s %v", out, e)
		}
	}
	var columns, history int
	if err := pool.QueryRow(ctx, `SELECT (SELECT count(*) FROM information_schema.columns WHERE table_schema='public' AND table_name IN ('first','last') AND column_name='label'),(SELECT count(*) FROM _gondra_migrations)`).Scan(&columns, &history); err != nil || columns != 2 || history != 2 {
		t.Fatalf("after retry: columns=%d history=%d err=%v", columns, history, err)
	}
}

// Close a real client socket while PostgreSQL is holding an uncommitted write.
func TestPoolRecoversAfterLostConnection(t *testing.T) {
	_, pool := testdb.Start(t, "../examples/basic/db/schema.sql")
	ctx, cancel := context.WithTimeout(t.Context(), 15*time.Second)
	defer cancel()
	conn, err := pool.Acquire(ctx)
	if err != nil {
		t.Fatal(err)
	}
	const email = "network-retry@example.com"
	var socketClosed bool
	err = db.New(conn).Transaction(ctx, func(tx *db.Client) error {
		if _, err := tx.User.Create().SetEmail(email).Save(ctx); err != nil {
			return err
		}
		if err := conn.Conn().PgConn().Conn().Close(); err != nil {
			return err
		}
		socketClosed = true
		_, err := tx.User.FindUnique().ByEmail(ctx, email)
		return err
	})
	conn.Release()
	if err == nil || !socketClosed {
		t.Fatalf("expected failed transaction after closing its transport: closed=%t err=%v", socketClosed, err)
	}
	client := db.New(pool)
	if count, err := client.User.Count(ctx); err != nil || count != 0 {
		t.Fatalf("uncommitted row after connection loss: count=%d err=%v", count, err)
	}
	saved, err := client.User.Create().SetEmail(email).Save(ctx)
	if err != nil {
		t.Fatal(err)
	}
	found, err := client.User.FindUnique().ByEmail(ctx, email)
	if err != nil || found.ID != saved.ID {
		t.Fatalf("retry: %+v %v", found, err)
	}
}
