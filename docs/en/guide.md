# LoadCompass Usage Guide

**English** | [简体中文](../zh-CN/guide.md)

This guide covers all LoadCompass (`lc` / `loadcompass`) commands, plan schemas (L1–L3), stop guards, diagnosis verdicts, and exit codes.

---

## 1. CLI Commands & Exit Codes

| Command | Purpose | Exit Codes |
| --- | --- | --- |
| `lc demo --out <dir>` | Render synthetic L0 baseline HTML + JSON | `0` ok, `2` input/path error |
| `lc observe --config <cfg> --data <dir> --out <dir>` | Analyze local sanitized K8s/Prometheus exports | `0` ok, `2` input error |
| `lc collect --kubeconfig <file> ... --out <dir>` | Read-only live K8s snapshots or Prometheus range history | `0` ok, `2` auth/input error |
| `lc plan --spec <json> --out <dir>` | Offline safety review for L1 / L2 / L3 specs (zero requests) | `0` ready/review, `3` blocked, `2` invalid |
| `lc run --plan <plan.json> --scenario <name> --base-url <origin> --out <dir>` | Execute `ready` plan via built-in native Rust engine with real-time stop guards and automatic W3C `traceparent` injection | `0` passed, `5` stopped by guard, `4` failed/timeout, `2` invalid |
| `lc traces --execution <exec.json> (--kubeconfig <file> --trace-namespace <ns> --trace-service <svc> \| --backend-url <url>) --out <dir>` | Read-only distributed trace collection & Span aggregation from Grafana Tempo, Jaeger, or Zipkin | `0` ok, `2` auth/input error |
| `lc diagnose --execution <exec.json> [--service <sum.json>] [--dependencies <deps.json>] [--criteria <crit.json>] [--traces <traces.json>] --out <dir>` | Pure-offline alignment, 6-layer elimination, internal Span attribution & capacity lower bound | `0` verified_lower_bound, `3` breached/invalid/inconclusive, `2` invalid |
| `lc report --diagnosis <diag.json> [--metrics <metrics.json>] --out <dir>` | Render self-contained zero-JS HTML report | `0` ok, `2` invalid |
| `lc compare --baseline <base> --candidate <cand> [options] --out <dir>` | 6-dimension comparability gate & regression check | `0` no_regression, `3` regressed/not_comparable, `2` invalid |

> **Output language (`--lang`)**: Report and diagnosis language automatically follows your OS/shell locale (Simplified Chinese in Chinese locales, English otherwise). Override anytime with `--lang en|zh` (highest priority) or `LC_LANG=en|zh` (`--lang` > `LC_LANG` > `LC_ALL` / `LC_MESSAGES` / `LANGUAGE` / `LANG` > OS locale > `en`).

---

## 2. L0 · Read-Only Resource & Traffic Collection

Short-window collection (`--minutes 5..120`, `--step-seconds 10..300`) automatically enables backend diagnostics:
- Historical container CPU/memory limits (`kube_pod_container_resource_limits`)
- Container CFS CPU throttling (`container_cpu_cfs_throttled_periods_total`)
- Pod network packet drops & container restarts
- Anonymized host node CPU saturation (`kube_pod_info` + `node_cpu_seconds_total`)
- Runtime metrics (JVM GC pause, blocked/waiting threads, HikariCP active ratio & pending queue)
- **Multi-standard HTTP endpoint traffic shares**: auto-detects OpenTelemetry (`http_server_request_duration_seconds_*`), Micrometer (`http_server_requests_seconds_*`), or generic Prometheus (`http_request_duration_seconds_*` / `http_requests_total`) and outputs sanitized read-only URI templates with suggested weights for L1 mixed-load testing.

---

## 3. L1 · Read-Only Planning, Runtime Auth & Weighted Mixes

See [examples/l1.1-plan.example.json](../../examples/l1.1-plan.example.json).

### Runtime Authentication Headers (`headers_from_env`)

Secrets are **never** written to plan files, scripts, metrics, or reports. Declare `headers_from_env` at the scenario or step level referencing `LC_*` environment variables only:

```json
{
  "name": "authenticated-browse",
  "headers_from_env": {
    "Authorization": "LC_AUTH_TOKEN",
    "X-Tenant-Id": "LC_TENANT_ID"
  },
  "steps": [ ... ]
}
```

Set `export LC_AUTH_TOKEN="Bearer ..."` before running `lc run`. Missing variables are caught before any request is sent; `--dry-run` works without setting secrets.

### Weighted Multi-Endpoint Mixes (`selection: "weighted"`)

Set `"selection": "weighted"` on a scenario and integer `"weight"` on each step to distribute traffic via a deterministic smooth-weighted schedule (reproducible across regression runs):

```json
{
  "name": "mixed-read",
  "selection": "weighted",
  "steps": [
    { "name": "list", "method": "GET", "path": "/api/items", "effect": "read", "weight": 60, "assertions": [...] },
    { "name": "detail", "method": "GET", "path": "/api/items/1", "effect": "read", "weight": 30, "assertions": [...] },
    { "name": "stats", "method": "GET", "path": "/api/stats", "effect": "read", "weight": 10, "assertions": [...] }
  ]
}
```

`lc diagnose` and `lc report` automatically display per-endpoint request shares, business success rates, P50/P95 latency, and TTFB.

### Guarded Execution, Distributed Tracing & Remote Non-Prod Gate

- By default `lc run` enables **HTTP/1.1 Keep-Alive connection pooling** per origin (reusing TCP/TLS sessions to reflect real client/gateway traffic and avoid handshake bottlenecks). Pass `--no-keepalive` to force a fresh TCP/TLS connection per request when specifically testing handshake/connection-churn capacity.
- By default `lc run` automatically injects a W3C Trace Context `traceparent: 00-<trace_id>-<span_id>-01` header on every request and captures the Top-N slowest request `trace_id`s into `execution.json` (`summary.slow_traces`). Pass `--no-trace-w3c` to disable header injection.
- Run `lc traces --execution <execution.json> --kubeconfig <file> --trace-namespace <ns> --trace-service <svc> --out <dir>` (or `--backend-url <http(s)://...>`) to read slow traces from **Grafana Tempo** (OTLP JSON), **Jaeger**, or **Zipkin v2** without port-forwarding. Pass `--traces <traces.json>` into `lc diagnose` to pinpoint dominant SQL statements, downstream HTTP/RPC spans (`TRACE_SPAN_BOTTLENECK`), and `N+1` call loops directly inside the offline HTML report.
- By default `lc run` allows loopback origins (`localhost`, `127.0.0.1`, `[::1]`) only.
- Authorized non-production targets require `--allow-remote-host <exact-host>` plus both `--max-error-rate` and `--max-stale-seconds` (production aliases like `prod`, `production`, `prd`, `live` are rejected).
- Optional `--max-p95-latency-ms` aborts early once recent latency samples (minimum 20) breach the threshold.

---

## 4. L2 · Isolated Write & Async Task Verification

See [examples/l2-write-plan.example.json](../../examples/l2-write-plan.example.json).

Declare `"level": "L2"` and an `"isolation"` contract:
1. **6 Isolation Domains**: `credentials`, `database`, `cache`, `queue`, `scheduler`, `external_calls` — each must be `"isolated"`, `"mock"`, or `"blocked"` (`"shared"` or `"unknown"` is blocked).
2. **Pre-flight Misrouting Probe** (`isolation.misrouting_probe`): sent *without* `marker_header` before load starts; must return an expected `4xx` status or execution aborts with zero load.
3. **Declarative Write & Async Polling**: steps support safe JSON `body` templates (`{{run_id}}`, `{{iter}}`, `{{vu}}`, `{{extracted.<var>}}`), `extract` JSON paths, and `poll` (with `done_values`, `failed_values`, `timeout_ms`, and optional `cancel`).
4. **Dual Accounting & Auto-Cleanup**: tracks `lc_submit_ok` / `lc_submit_duration_ms` separately from `lc_terminal_ok` / `lc_completion_duration_ms` (`--max-terminal-failure-rate` stop guard), drains in-flight tasks via `gracefulStop`, runs `isolation.cleanup` in `finally`, and verifies zero leftover records via `isolation.residue_check`.

---

## 5. L3 · Multi-Service Full-Chain Verification

See [examples/l3-chain-plan.example.json](../../examples/l3-chain-plan.example.json).

Declare `"level": "L3"` with both `"isolation"` and `"chain"`:
1. **Multi-Service Topology**: `chain.services` requires `>= 2` services with `mode: "real_isolated"` and rejects `"shared"` / `"unknown"`. Remaining `"mock"` services and `environment_diffs` are explicitly disclosed in diagnosis and HTML reports.
2. **Correlation & Late-Callback Guard**: propagates per-iteration `X-LoadCompass-Trace` (`<run_id>-<iter>`) across all hops, and validates `chain.late_callback_probe` (`4xx` rejection) before sending load.
3. **Hop Attribution**: after drain and before cleanup, queries `chain.trace_query` to aggregate per-service P50/P95/Max latency, end-to-end latency shares, retries, duplicate deliveries, consumer restarts, and bottleneck hop (`CHAIN_HOP_BOTTLENECK`).

---

## 6. Key Diagnosis Verdicts & Comparability Rules

- **Verdicts**: `verified_lower_bound` (stable proven lower bound), `threshold_breached` (SLO/lifecycle threshold exceeded), `invalid_measurement` (generator saturated, concurrency capped, or safety probe failed), `inconclusive` (insufficient service/window coverage).
- **6-Dimension Comparability (`lc compare`)**: verifies `scenario_and_load` (including `level`, weights, and L3 topology), `revision`, `quota_and_replicas`, `data_scale` (blocks by default when unverified unless `--allow-unverified-scale` is passed with both missing), `sampling`, and `dependencies`.
