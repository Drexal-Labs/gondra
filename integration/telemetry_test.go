package integration_test

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/Drexal-Labs/gondra/examples/basic/db"
	"github.com/Drexal-Labs/gondra/integration/testdb"
	"github.com/Drexal-Labs/gondra/runtime"
	"go.opentelemetry.io/otel/codes"
	sdktrace "go.opentelemetry.io/otel/sdk/trace"
	"go.opentelemetry.io/otel/sdk/trace/tracetest"
)

func TestTelemetry(t *testing.T) {
	url, pool := testdb.Start(t, "../examples/basic/db/schema.sql")
	ctx := t.Context()
	var logs bytes.Buffer
	recorder := tracetest.NewSpanRecorder()
	provider := sdktrace.NewTracerProvider(sdktrace.WithSpanProcessor(recorder))
	defer provider.Shutdown(ctx)
	tracer := provider.Tracer("gondra-test")
	opts := runtime.Options{Debug: true, Logger: slog.New(slog.NewJSONHandler(&logs, nil)), Tracer: tracer, MaxConns: 2}
	client, err := db.OpenWithOptions(ctx, url, opts)
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	ctx, parent := tracer.Start(ctx, "request")
	defer parent.End()
	const sensitive = "personal-data@example.com"
	if err := client.Transaction(ctx, func(tx *db.Client) error { _, err := tx.User.Create().SetEmail(sensitive).Save(ctx); return err }); err != nil {
		t.Fatal(err)
	}
	if _, err := client.User.Create().SetEmail(sensitive).Save(ctx); !errors.Is(err, runtime.ErrUnique) {
		t.Fatal(err)
	}
	if _, err := client.User.CreateMany(ctx, client.User.Create().SetEmail("batch-1@example.com"), client.User.Create().SetEmail("batch-2@example.com")); err != nil {
		t.Fatal(err)
	}
	stats := client.Stats()
	if stats.Queries != 4 || stats.Errors != 1 || stats.Batches != 1 || stats.Duration <= 0 || stats.Pool == nil || stats.Pool.Max != 2 {
		t.Fatalf("unexpected stats: %+v", stats)
	}
	spans := recorder.Ended()
	if len(spans) != 3 || spans[0].Parent().SpanID() != parent.SpanContext().SpanID() || spans[1].Status().Code != codes.Error {
		t.Fatalf("unexpected spans: %+v", spans)
	}
	for _, span := range spans {
		attributes := fmt.Sprint(span.Name(), span.Attributes(), span.Events(), span.Status())
		if strings.Contains(attributes, sensitive) || strings.Contains(attributes, url) {
			t.Fatal("sensitive value in exported span")
		}
	}
	var events []map[string]any
	for _, line := range strings.Split(strings.TrimSpace(logs.String()), "\n") {
		var event map[string]any
		if err := json.Unmarshal([]byte(line), &event); err != nil {
			t.Fatal(err)
		}
		events = append(events, event)
	}
	if len(events) != 3 || events[0]["parameters"] != "[REDACTED]" || events[0]["trace_id"] != parent.SpanContext().TraceID().String() || events[1]["error_type"] != "23505" {
		t.Fatalf("unexpected events: %+v", events)
	}
	if strings.Contains(logs.String(), sensitive) || strings.Contains(logs.String(), url) {
		t.Fatal("sensitive value in telemetry")
	}
	client.Debug(false)
	logs.Reset()
	if _, err := client.User.FindMany().All(ctx); err != nil {
		t.Fatal(err)
	}
	if logs.Len() != 0 {
		t.Fatal("unexpected query log after disabling Debug")
	}
	observed := runtime.Observe(pool, runtime.Options{Logger: opts.Logger, SlowQuery: time.Nanosecond})
	if _, err := observed.Exec(ctx, "SELECT 'literal-private-data'"); err != nil {
		t.Fatal(err)
	}
	if observed.Stats().SlowOperations != 1 || !strings.Contains(logs.String(), `"slow":true`) || strings.Contains(logs.String(), "literal-private-data") {
		t.Fatalf("unsafe or missing slow-query log: %s", logs.String())
	}
	canceled, cancel := context.WithCancel(ctx)
	cancel()
	if _, err := observed.Exec(canceled, "SELECT 1"); !errors.Is(err, context.Canceled) {
		t.Fatal(err)
	}
}

func TestEnumArrayCatalogName(t *testing.T) {
	url, pool := testdb.Start(t, "")
	ctx := t.Context()
	// An existing _mood type forces PostgreSQL to pick a different array name
	// for mood; a Go named enum slice must still round-trip over pgx.
	if _, err := pool.Exec(ctx, `CREATE TYPE _mood AS ENUM ('reserved'); CREATE TYPE mood AS ENUM ('calm','happy')`); err != nil {
		t.Fatal(err)
	}
	custom, err := runtime.Open(ctx, url, "mood")
	if err != nil {
		t.Fatal(err)
	}
	defer custom.Close()
	type mood string
	var values []mood
	if err := custom.QueryRow(ctx, `SELECT $1::mood[]`, []mood{"calm", "happy"}).Scan(&values); err != nil || len(values) != 2 || values[1] != "happy" {
		t.Fatalf("enum array: %v, %v", values, err)
	}
}
