package runtime

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"log/slog"
	"strings"
	"sync/atomic"
	"time"

	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
	"go.opentelemetry.io/otel/attribute"
	"go.opentelemetry.io/otel/codes"
	"go.opentelemetry.io/otel/trace"
)

// Options controls connection pooling and query telemetry. The zero value uses
// pgx pool defaults and retains aggregate counters with logging/tracing off.
type Options struct {
	MaxConns, MinConns int32
	Debug              bool
	SlowQuery          time.Duration
	Logger             *slog.Logger
	Tracer             trace.Tracer
}

type PoolStats struct {
	Total, Idle, Acquired, Max int32
	Acquires, CanceledAcquires int64
	AcquireDuration            time.Duration
}

type Stats struct {
	Queries, Batches, Errors, SlowOperations uint64
	Duration                                 time.Duration
	Pool                                     *PoolStats
}

type observer struct {
	options                               Options
	debug                                 atomic.Bool
	queries, batches, errors, slow, nanos atomic.Uint64
	pool                                  interface{ Stat() *pgxpool.Stat }
}

// ObservedExecutor records query lifetimes through the final row scan or Close.
// Its transaction children share counters, configuration and pool statistics.
type ObservedExecutor struct {
	executor Executor
	obs      *observer
}

// Observe binds instrumentation to any pgx-compatible executor once.
func Observe(executor Executor, options Options) *ObservedExecutor {
	if bound, ok := executor.(interface{ observation() *ObservedExecutor }); ok {
		return bound.observation()
	}
	if options.Logger == nil {
		options.Logger = slog.Default()
	}
	o := &observer{options: options}
	o.debug.Store(options.Debug)
	o.pool, _ = executor.(interface{ Stat() *pgxpool.Stat })
	return &ObservedExecutor{executor: executor, obs: o}
}

func (e *ObservedExecutor) observation() *ObservedExecutor { return e }
func (e *ObservedExecutor) Debug(enabled bool)             { e.obs.debug.Store(enabled) }
func (e *ObservedExecutor) Stats() Stats {
	o := e.obs
	s := Stats{Queries: o.queries.Load(), Batches: o.batches.Load(), Errors: o.errors.Load(), SlowOperations: o.slow.Load(), Duration: time.Duration(o.nanos.Load())}
	if o.pool != nil {
		p := o.pool.Stat()
		s.Pool = &PoolStats{Total: p.TotalConns(), Idle: p.IdleConns(), Acquired: p.AcquiredConns(), Max: p.MaxConns(), Acquires: p.AcquireCount(), CanceledAcquires: p.CanceledAcquireCount(), AcquireDuration: p.AcquireDuration()}
	}
	return s
}

// QueryID identifies a statement template for correlation without logging SQL or values.
func QueryID(sql string) string {
	sum := sha256.Sum256([]byte(sql))
	return hex.EncodeToString(sum[:12])
}

func operation(sql string) string {
	s := strings.TrimSpace(sql)
	i := strings.IndexAny(s, " \t\n\r(")
	if i >= 0 {
		s = s[:i]
	}
	if len(s) > 8 {
		return "QUERY"
	}
	switch strings.ToUpper(s) {
	case "SELECT", "INSERT", "UPDATE", "DELETE", "WITH", "MERGE", "COPY", "CREATE", "ALTER", "DROP", "SET", "BATCH", "SHOW", "EXPLAIN":
		return strings.ToUpper(s)
	}
	return "QUERY"
}

func errorKind(err error) string {
	if err == nil {
		return ""
	}
	var pgErr *pgconn.PgError
	switch {
	case errors.Is(err, context.Canceled):
		return "canceled"
	case errors.Is(err, context.DeadlineExceeded):
		return "deadline"
	case errors.As(err, &pgErr):
		if len(pgErr.Code) == 5 {
			for _, ch := range pgErr.Code {
				if (ch < 'A' || ch > 'Z') && (ch < '0' || ch > '9') {
					return "postgresql"
				}
			}
			return pgErr.Code
		}
		return "postgresql"
	default:
		return "database_error"
	}
}

type observation struct {
	obs               *observer
	start             time.Time
	sql               string
	parameters, count int
	batch             bool
	span              trace.Span
	finished          bool
}

func (e *ObservedExecutor) start(ctx context.Context, sql string, parameters, count int, batch bool) (context.Context, *observation) {
	o := &observation{obs: e.obs, start: time.Now(), sql: sql, parameters: parameters, count: count, batch: batch}
	if t := e.obs.options.Tracer; t != nil {
		op := operation(sql)
		ctx, o.span = t.Start(ctx, "postgresql "+op, trace.WithSpanKind(trace.SpanKindClient), trace.WithAttributes(attribute.String("db.system.name", "postgresql"), attribute.String("db.operation.name", op), attribute.String("gondra.query.id", QueryID(sql)), attribute.Int("gondra.parameters.count", parameters), attribute.Int("gondra.statements.count", count)))
	}
	return ctx, o
}

func (o *observation) finish(ctx context.Context, err error) {
	if o.finished {
		return
	}
	o.finished = true
	duration := time.Since(o.start)
	m := o.obs
	m.queries.Add(uint64(o.count))
	if o.batch {
		m.batches.Add(1)
	}
	m.nanos.Add(uint64(duration))
	kind := errorKind(err)
	if kind != "" {
		m.errors.Add(1)
	}
	slow := m.options.SlowQuery > 0 && duration >= m.options.SlowQuery
	if slow {
		m.slow.Add(1)
	}
	if o.span != nil {
		if kind != "" {
			o.span.SetAttributes(attribute.String("error.type", kind))
			o.span.SetStatus(codes.Error, kind)
		}
		o.span.SetAttributes(attribute.Bool("gondra.query.slow", slow))
		defer o.span.End()
	}
	if !m.debug.Load() && !slow {
		return
	}
	level := slog.LevelInfo
	if slow {
		level = slog.LevelWarn
	}
	if kind != "" {
		level = slog.LevelError
	}
	args := []slog.Attr{slog.String("operation", operation(o.sql)), slog.String("query_id", QueryID(o.sql)), slog.Duration("duration", duration), slog.Int("statements", o.count), slog.Int("parameter_count", o.parameters), slog.Bool("slow", slow)}
	if o.parameters > 0 {
		args = append(args, slog.String("parameters", "[REDACTED]"))
	}
	if kind != "" {
		args = append(args, slog.String("error_type", kind))
	}
	if sc := trace.SpanContextFromContext(ctx); sc.IsValid() {
		args = append(args, slog.String("trace_id", sc.TraceID().String()), slog.String("span_id", sc.SpanID().String()))
	}
	m.options.Logger.LogAttrs(ctx, level, "gondra.query", args...)
}

func (o Options) validate() error {
	if o.MaxConns < 0 || o.MinConns < 0 || (o.MaxConns != 0 && o.MinConns > o.MaxConns) {
		return fmt.Errorf("invalid PostgreSQL pool connection limits")
	}
	if o.SlowQuery < 0 {
		return fmt.Errorf("slow query threshold must be nonnegative")
	}
	return nil
}
