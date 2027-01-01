# LoadCompass Usage Guide

**English** | [简体中文](../zh-CN/guide.md)

This guide covers all LoadCompass (`lc` / `loadcompass`) commands, plan schemas (L1–L3), stop guards, diagnosis verdicts, and exit codes.

---

## 1. CLI Commands & Exit Codes

| Command | Purpose | Exit Codes |
| --- | --- | --- |
| `lc demo --out <dir>` | Render synthetic L0 baseline HTML + JSON | `0` ok, `2` input/path error |
| `lc observe --config <cfg> --data <dir> --out <dir>` | Analyze local sanitized K8s/Prometheus exports | `0` ok, `2` input error |
| `lc collect (--kubeconfig <file> \| --telemetry-url <url>) ... --out <dir>` | Read-only live K8s snapshots or Prometheus range history (with optional `--signal-profile <json>` for custom middleware/runtime/gateway signals) | `0` ok, `2` auth/input error |
| `lc plan --spec <json> --out <dir>` | Offline safety review for L1 / L2 / L3 specs (zero requests) | `0` ready/review, `3` blocked, `2` invalid |
| `lc quick <url> [-r <rps>] [-d <s>] [-p <proto>] [--warmup] [-o <dir>]` | One-line guarded read-only probe (`GET`/`HEAD`; prints a structured terminal card when `-o/--out` is omitted, or writes `plan.json` + `execution.json` + `metrics.json`) | `0` passed, `5` stopped by guard, `4` failed/timeout, `2` invalid |
| `lc run --plan <plan.json> --scenario <name> --base-url <origin> [--shard i/N] [--warmup] --out <dir>` | Execute `ready` plan via built-in native Rust engine (`http1`/`http2`/`http3`/`grpc`/`sse`/`websocket`, single-stream `steps`, concurrent `workloads`, stateful `phases`, live progress; `-q` to silence) | `0` passed, `5` stopped by guard, `4` failed/timeout, `2` invalid |
| `lc merge --input <shard-dir>... --out <dir>` | Offline merge of stateless `1..=N` sharded runs (HDR latency histograms, 4-layer traffic, `error_breakdown`, and worst-shard headroom) | `0` passed, `5` stopped, `4` failed, `2` invalid |
| `lc discover --plan <plan.json> --scenario <name> --base-url <origin> --rates <r1,r2,...> --out <dir>` | Execute stepped ceiling discovery with client + live host/Pod backpressure guards (`--telemetry-url` or `--kubeconfig`) and Sweet Spot / Saturation Knee detection | `0` ok, `2` invalid |
| `lc traces --execution <exec.json> (--kubeconfig <file> --trace-namespace <ns> --trace-service <svc> \| --backend-url <url>) --out <dir>` | Read-only distributed trace collection & Span aggregation from Grafana Tempo, Jaeger, or Zipkin | `0` ok, `2` auth/input error |
| `lc profile (--input <file> \| --backend-url <url> \| --kubeconfig <file> ...) --out <dir>` | Normalize offline Pyroscope/`pprof -top`/folded-stack CPU profiles or read-only query Pyroscope history | `0` ok, `2` auth/input error |
| `lc diagnose --execution <exec.json> [--service <sum.json>] [--dep-service <spec>] [--dependencies <deps.json>] [--criteria <crit.json>] [--traces <traces.json>] [--profile <prof.json>] --out <dir>` | Pure-offline alignment, 6-layer elimination, internal Span & CPU profile attribution, cold-start hint & capacity lower bound | `0` verified_lower_bound, `3` breached/invalid/inconclusive, `2` invalid |
| `lc report (--diagnosis [Label=]<diag.json>... [--metrics <metrics.json>] [--title <text>] [--prod-replicas <N>] [--user-rpm <M>] \| --discovery <discovery.json>) --out <dir>` | Render self-contained zero-JS offline HTML report (single diagnosis, multi-scenario executive summary with CPU/memory & transparent capacity estimates, or discovery sizing curve) | `0` ok, `2` invalid |
| `lc compare --baseline <base> --candidate <cand> [--mode regression\|scaling] --out <dir>` | 6-dimension comparability gate, regression check, and `1 -> 2 -> N` scaling linearity audit | `0` no_regression/scaling_linear, `3` regressed/sublinear/not_comparable, `2` invalid |
| `lc mcp` | Strictly offline/read-only stdio JSON-RPC 2.0 MCP server for coding agents (`lc_demo`, `lc_observe`, `lc_plan`, `lc_diagnose`, `lc_report`, `lc_compare`, `lc_profile`) | `0` ok, `2` error |

> **Output language (`--lang`)**: Report and diagnosis language automatically follows your OS/shell locale (Simplified Chinese in Chinese locales, English otherwise). Override anytime with `--lang en|zh` (highest priority) or `LC_LANG=en|zh` (`--lang` > `LC_LANG` > `LC_ALL` / `LC_MESSAGES` / `LANGUAGE` / `LANG` > OS locale > `en`).

---

## 2. L0 · Read-Only Resource & Traffic Collection

### Standard L0 Pre-Flight Checklist (Before Any Load Test)

Before sending load, run a read-only short-window collection to verify replica health, resource limits, Prometheus coverage, and read-only endpoint shares:

```sh
out=$(mktemp -d)
lc collect \
  --kubeconfig /path/to/nonprod.kubeconfig \
  --environment staging \
  --namespace app-ns \
  --deployment catalog \
  --container api \
  --prom-namespace monitoring \
  --minutes 30 \
  --step-seconds 15 \
  --out "$out/l0-30m"
```

Verify four prerequisites in `$out/l0-30m/summary.json`:
1. **Stable replicas & revision**: `desired == ready == available` with no active rollout.
2. **Consistent container limits**: CPU and memory `limits` are configured across all replicas.
3. **Observability coverage**: cAdvisor and kube-state-metrics are present; confirm JVM/HikariCP or app HTTP metrics if diagnosing runtime bottlenecks.
4. **Endpoint weights**: use `endpoint_shares` (when available) to seed your L1 weighted mix instead of guessing.

Short-window collection (`--minutes 2..120`, `--step-seconds 5..300`) automatically filters well-known non-application sidecars and non-Prometheus-server/headless Services, and enables backend diagnostics:
- Historical container CPU/memory limits (`kube_pod_container_resource_limits`)
- Container CFS CPU throttling (`container_cpu_cfs_throttled_periods_total`)
- Pod network packet drops & container restarts
- Anonymized host node CPU saturation (`kube_pod_info` + `node_cpu_seconds_total`)
- Runtime metrics (JVM GC pause, blocked/waiting threads, HikariCP active ratio & pending queue)
- **Multi-standard HTTP endpoint traffic shares**: auto-detects OpenTelemetry (`http_server_request_duration_seconds_*`), Micrometer (`http_server_requests_seconds_*`), or generic Prometheus (`http_request_duration_seconds_*` / `http_requests_total`) and outputs sanitized read-only URI templates with suggested weights for L1 mixed-load testing.

---

## 3. L1 · Read-Only Planning, Quick Probe, Runtime Auth & Weighted Mixes

See the single-endpoint example [examples/l1.1-plan.example.json](../../examples/l1.1-plan.example.json) and the ready-to-copy multi-endpoint weighted template [examples/l1-weighted-mix.example.json](../../examples/l1-weighted-mix.example.json).

### Zero-Config Read-Only Quick Probe (`lc quick`)

For a fast single-URL read-only check without authoring a `spec.json` or creating an output directory first:

```sh
# Terminal-only structured summary card (positional <URL> or --url <URL>)
lc quick http://127.0.0.1:8080/api/items?page=1 -r 20 -d 10 --expect-contains '"items"'

# Optional: persist standard artifacts (-o/--out) for lc diagnose & lc report
out=$(mktemp -d)
lc quick http://127.0.0.1:8080/api/items?page=1 -r 20 -d 10 --warmup -o "$out/quick"
```

- **Built-in guardrails**: `lc quick` only permits `GET`/`HEAD` (refusing writes), supports `-p/--protocol http1|http2|http3|sse|websocket` (`http3` requires `https://`), `--warmup` (automatic steady-state convergence warmup excluded from steady metrics), and optional `--ca-cert <PEM>` (extending `rustls` trust roots without ever disabling verification), enables `--max-error-rate 0.05` and `--max-stale-seconds 10` by default, enforces loopback-only unless `--allow-remote-host` and a non-production `--environment` alias are supplied, and supports `--header-from-env HEADER=LC_ENV_VAR` with zero credential persistence.
- **Terminal-first or artifact handoff**: omitting `-o/--out` prints a structured EN/ZH summary card directly to stdout with zero files written; passing `-o/--out <dir>` writes standard `plan.json`, `execution.json`, and `metrics.json` (plus W3C `slow_traces`) ready for `lc diagnose`, `lc traces`, and `lc report`. Use `--expect-json-path <$.path> --expect-json-type <type>` or `--expect-contains <text>` for business assertions.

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

- By default `lc run` enables **connection pooling & multiplexing** per origin over a unified pure-Rust `rustls` TLS stack (`"protocol": "http1" | "http2" | "http3" | "grpc" | "sse" | "websocket"` on scenarios/steps/workloads/phases — covering HTTP/1.1 Keep-Alive, HTTP/2 ALPN/`h2c`, zero-`protoc` gRPC unary framing, native HTTP/3 QUIC multiplexing, SSE streaming with TTFT / `sse_metrics` / `sse_events_min`, and `ws://`/`wss://` WebSocket exchanges with RTT / `websocket_metrics`). Enable automatic steady-state convergence warmup with `load.warmup: true` or `--warmup` (when omitted, `lc diagnose` automatically flags opening cold-start spikes). Pass `--ca-cert <PEM>` on `lc quick` / `lc run` / `lc discover` to trust internal non-production CA certificates while keeping strict TLS verification, or `--no-keepalive` to force a fresh connection per request when specifically testing handshake/connection-churn capacity.
- By default `lc run` automatically injects a W3C Trace Context `traceparent: 00-<trace_id>-<span_id>-01` header on every request and captures the Top-N slowest request `trace_id`s into `execution.json` (`summary.slow_traces`). Pass `--no-trace-w3c` to disable header injection.
- Run `lc traces --execution <execution.json> --kubeconfig <file> --trace-namespace <ns> --trace-service <svc> --out <dir>` (or `--backend-url <http(s)://...>`) to read slow traces from **Grafana Tempo** (OTLP JSON), **Jaeger**, or **Zipkin v2** without port-forwarding. Pass `--traces <traces.json>` into `lc diagnose` to pinpoint dominant SQL statements, downstream HTTP/RPC spans (`TRACE_SPAN_BOTTLENECK`), and `N+1` call loops directly inside the offline HTML report.
- By default `lc run` allows loopback origins (`localhost`, `127.0.0.1`, `[::1]`) only.
- Authorized non-production targets require `--allow-remote-host <exact-host>` plus both `--max-error-rate` and `--max-stale-seconds` (production aliases like `prod`, `production`, `prd`, `live` are rejected).
- Optional `--max-p95-latency-ms` aborts early once recent latency samples (minimum 20) breach the threshold.

### Standard L1 Stepped Mix Playbook (T1 → T2 → T3)

Use this repeatable stepped workflow for any HTTP service on Kubernetes:

1. **Prepare tier specs**: copy [examples/l1-weighted-mix.example.json](../../examples/l1-weighted-mix.example.json) and create stepped tiers (for example `T1: 10 req/s × 60s, max_concurrency 20` → `T2: 25 req/s × 60s, max_concurrency 50` → `T3: 50 req/s × 60s, max_concurrency 100`). Keep `max_concurrency >= target_rps * slo_p95_seconds * 2` so the generator does not bottleneck first.
2. **Execute one tier at a time**:
   - `lc plan --spec "$out/t1-spec.json" --out "$out/t1/plan"` (require `status == ready`)
   - `lc run ... --dry-run` (verify config with zero traffic)
   - `lc run ... --allow-remote-host "$HOST" --max-error-rate 0.05 --max-stale-seconds 10 --max-p95-latency-ms 1500`
   - Immediately run aligned `lc collect --minutes 5 --step-seconds 10 --out "$out/t1/l0"`
   - Optionally run `lc traces --execution "$out/t1/run/execution.json" ... --out "$out/t1/traces"`
   - Run `lc diagnose --execution ... --service ... --criteria ... [--traces ...] --out "$out/t1/diag"` and `lc report ... --out "$out/t1/report"`
3. **Stop rule**: only advance to the next tier when `lc run` exits `0` and `lc diagnose` exits `0` (`verified_lower_bound`). Stop immediately on exit code `5` (guard stop) or `threshold_breached` / `invalid_measurement`; the highest passed tier defines your verified capacity lower bound, and per-endpoint Span cards in `report.html` isolate the exact bottleneck to optimize before retesting with `lc compare`.

### Native Stepped Ceiling Discovery (`lc discover`) & Capacity Sizing Reports

To automate stepped discovery with live server/node backpressure guards instead of running tiers manually:

```sh
lc discover \
  --plan "$out/plan/plan.json" \
  --scenario browse \
  --base-url "https://$HOST" \
  --allow-remote-host "$HOST" \
  --rates 50,100,160,220 \
  --step-duration 45 \
  --cooldown-seconds 5 \
  --max-error-rate 0.01 \
  --max-stale-seconds 10 \
  --max-host-cpu-ratio 0.85 \
  --max-pod-memory-ratio 0.80 \
  --kubeconfig /path/to/nonprod.kubeconfig \
  --namespace app-ns \
  --prom-namespace monitoring \
  --out "$out/discover"
```

- Stepping above static remote non-production caps requires at least one live backpressure guard (`--max-host-cpu-ratio` or `--max-pod-memory-ratio`) backed by `--kubeconfig` or `--telemetry-url`.
- `lc discover` writes per-tier artifacts (`tier-01/`, `tier-02/`, ...), `discovery.json`, `discovery.md`, and a zero-JS `report.html` (also re-renderable anytime via `lc report --discovery discovery.json --out <dir>`) containing inline SVG throughput/P95 and host/Pod resource curves, Sweet Spot & Saturation Knee markers, HTTP QPS vs. business TPS mapping, and Daily HA / HPA sizing recommendations.

---

## 4. L2 · Isolated Write, Mixed Workloads & Stateful Lifecycles

See [examples/l2-write-plan.example.json](../../examples/l2-write-plan.example.json) and the drop-in Kubernetes sandbox kit [examples/k8s-l2-sandbox/README.md](../../examples/k8s-l2-sandbox/README.md) (shared WireMock, zero-code Nginx misrouting guard, config-driven cleanup sidecar, and target Deployment/ServiceMonitor template).

Declare `"level": "L2"` and an `"isolation"` contract:
1. **6 Isolation Domains**: `credentials`, `database`, `cache`, `queue`, `scheduler`, `external_calls` — each must be `"isolated"`, `"mock"`, or `"blocked"` (`"shared"` or `"unknown"` is blocked).
2. **Pre-flight Misrouting Probe** (`isolation.misrouting_probe`): sent *without* `marker_header` before load starts (supports safe non-credential `headers` such as `Idempotency-Key`); must return an expected `4xx` status or execution aborts with zero load.
3. **Declarative Write, Safe Dynamic Headers & Async Polling**: steps support safe JSON `body` templates and non-credential `headers` templates (e.g. `"Idempotency-Key": "lc-{{run_id}}-{{iter}}"` — credential headers/values remain strictly forbidden and must use `headers_from_env` with `LC_*`), `extract` JSON paths, and `poll` (with `done_values`, `failed_values`, `timeout_ms`, and optional `cancel`).
4. **Concurrent Mixed Workloads (`workloads`) & Stateful Multi-Phase Lifecycles (`phases`)**:
   - Declare `"workloads": [...]` on a scenario to run multiple streams concurrently (such as a weighted L1 read mix alongside an L2 async write stream) with unified 4-layer metrics and per-workload breakdowns (`summary.by_workload`).
   - Declare `"phases": [...]` on an L2/L3 scenario to chain lifecycle stages (`CREATE -> STOP -> DELETE`): an earlier phase exports extracted IDs via `"export_pool": {"pool": "env_ids", "from_extract": "env_id"}` and later phases consume them via `"from_pool": "env_ids"` and `{{pool.env_ids}}` placeholders, reporting `summary.by_phase` with unified drain, cleanup, and zero-residue verification.
5. **Dual Accounting & Auto-Cleanup**: tracks `lc_submit_ok` / `lc_submit_duration_ms` separately from `lc_terminal_ok` / `lc_completion_duration_ms` (`--max-terminal-failure-rate` stop guard), drains in-flight tasks via `gracefulStop`, runs `isolation.cleanup` in `finally`, and verifies zero leftover records via `isolation.residue_check`.

---

## 5. L3 · Multi-Service Full-Chain Verification

See [examples/l3-chain-plan.example.json](../../examples/l3-chain-plan.example.json) and the progressive de-mocking & shadow-traffic playbook [examples/l3-progressive-democking/README.md](../../examples/l3-progressive-democking/README.md) (including synthetic retry-storm/backpressure fixtures).

Declare `"level": "L3"` with both `"isolation"` and `"chain"`:
1. **Multi-Service Topology**: `chain.services` requires `>= 2` services with `mode: "real_isolated"` and rejects `"shared"` / `"unknown"`. Remaining `"mock"` services and `environment_diffs` are explicitly disclosed in diagnosis and HTML reports.
2. **Correlation & Late-Callback Guard**: propagates per-iteration `X-LoadCompass-Trace` (`<run_id>-<iter>`) across all hops, and validates `chain.late_callback_probe` (`4xx` rejection) before sending load.
3. **Hop, Timeout & Retry-Storm Attribution**: after drain and before cleanup, queries `chain.trace_query` to aggregate per-service P50/P95/Max latency, end-to-end latency shares, hop timeouts/backpressure rejections, retries, duplicate deliveries, consumer restarts, dominant bottleneck hop (`CHAIN_HOP_BOTTLENECK`), and cross-service retry storms (`CHAIN_RETRY_AMPLIFICATION` / `CHAIN_RETRY_STORM`).

---

## 6. Key Diagnosis Verdicts, Tuning Levers & Comparability Rules

- **Verdicts**: `verified_lower_bound` (stable proven lower bound), `threshold_breached` (SLO/lifecycle threshold exceeded), `invalid_measurement` (generator saturated, concurrency capped, or safety probe failed), `inconclusive` (insufficient service/window coverage).
- **Parameter & Mechanism Tuning Levers (`tuning_recommendations`)**: LoadCompass synthesizes framework-agnostic tuning guidance across five universal levers (`concurrency_sizing`, `connection_pool`, `batching_and_caching`, `gateway_and_timeout`, `runtime_and_quota`) directly in `diagnosis.json`, `diagnosis.md`, and `report.html`. For L2/L3 async workloads with local queueing and resource headroom, `concurrency_sizing` computes a Little's Law recommended per-replica concurrency range bounded by a 70% DB-pool/CPU safety guardrail (or explicitly advises `hold` when resources are already constrained).
- **Experiment Parameter Snapshots & Diff (`--param KEY=VALUE`)**: Pass repeatable sanitized `--param KEY=VALUE` flags to `lc run` or `lc diagnose` (e.g. `--param worker_capacity=12 --param db_pool_max=20`; secret-like keys such as `password`, `token`, `secret`, `auth` are rejected). Parameters appear as a snapshot in diagnosis reports and are automatically diffed in `lc compare` (`parameter_changes`) without blocking comparability.
- **Real & Mock Dependency Telemetry (`--dep-service NAME[:KIND][:MODE]=SUMMARY_JSON`)**: Pass repeatable `--dep-service` flags to `lc diagnose` (for example `--dep-service mysql:db=mysql-l0/summary.json --dep-service wiremock:mock=wiremock-l0/summary.json`) using standard L0 `summary.json` files produced by `lc collect`. LoadCompass aligns each real middleware/downstream Pod's CPU, memory, CFS CPU throttling, and restarts to the load window, elevating saturated real dependencies (`DEPENDENCY_BOTTLENECK`) ahead of secondary app-side symptoms. When a sandbox mock Pod (`mode=mock`, explicit via `:mock` or inferred from mock/stub names) saturates CPU/memory, throttles, restarts, or errors, LoadCompass classifies it as test-fixture distortion (`MOCK_DEPENDENCY_SATURATED` → `invalid_measurement`, action `relieve_mock_dependency_fixture`) instead of misattributing the bottleneck to the target service.
- **Capacity Discovery When Peak Traffic Is Unknown**: When business peak traffic is not known upfront, fix your target baseline Pod and dependency quotas first (do not endlessly add CPU/memory on every bottleneck). Derive the starting tier from L0 production RPS (if available) or a conservative low-rate baseline, step up gradually until the first real bottleneck appears, then stop and publish the verified capacity envelope plus overload behavior—only optimize obvious software inefficiencies or scale quotas if the verified lower bound falls below actual business needs.
- **6-Dimension Comparability (`lc compare`)**: verifies `scenario_and_load` (including `level`, weights, and L3 topology), `revision`, `quota_and_replicas`, `data_scale` (blocks by default when unverified unless `--allow-unverified-scale` is passed with both missing), `sampling`, and `dependencies`.

---

## 7. Multi-Replica Scaling, Built-In MCP Server & CI/CD Regression Gates

LoadCompass works in **any environment** (bare-metal Linux, VMs, Docker/Compose, or Kubernetes):

- **Multi-Replica Horizontal Scaling Audit (`lc compare --mode scaling`)**: compare a `1`-replica baseline diagnosis against a `2..N`-replica candidate diagnosis on the same revision and per-replica quota to measure throughput scaling efficiency (`scaling_linear` >= 85% vs. `scaling_sublinear`) and surface multi-replica concurrency contention (`SUBLINEAR_THROUGHPUT`, `TAIL_LATENCY_AMPLIFICATION`, `CONFLICT_OR_ERROR_AMPLIFICATION`, `DB_LOCK_AMPLIFICATION`, `CPU_EFFICIENCY_DROP`).
- **Native Stdio MCP Server (`lc mcp`)**: expose strictly offline/read-only analysis tools (`lc_demo`, `lc_observe`, `lc_plan`, `lc_diagnose`, `lc_report`, `lc_compare`, `lc_profile`) over JSON-RPC 2.0 stdio to coding agents. Remote load execution (`run`/`discover`) and cluster mutations are intentionally never exposed via MCP so agents cannot bypass explicit per-run human authorization:
  ```json
  {
    "mcpServers": {
      "load-compass": {
        "command": "lc",
        "args": ["mcp"]
      }
    }
  }
  ```
- **Turnkey CI/CD Regression Gates**: copy and adapt the ready-to-use templates to fail pull/merge requests non-zero (`exit 3`) on performance regressions while posting `comparison.md` and uploading zero-JS HTML reports:
  - GitHub Actions: [examples/ci/github-actions-regression.yml](../../examples/ci/github-actions-regression.yml)
  - GitLab CI: [examples/ci/gitlab-ci-regression.yml](../../examples/ci/gitlab-ci-regression.yml)

---

## 8. Cluster-Scale Stateless Sharded Load (`lc run --shard i/N` + `lc merge`)

Scale horizontally across bare-metal/VM hosts, Docker Compose workers, or Kubernetes Indexed `Job` pods without a stateful controller plane:

```sh
# Run N independent worker shards in parallel (e.g. via K8s Indexed Job, Docker Compose, or SSH)
for i in 1 2 3 4; do
  lc run --plan plan/plan.json --scenario weighted-read \
    --base-url "http://127.0.0.1:8080" \
    --shard "${i}/4" --run-group "cluster-scale-1" \
    --out "out/shard-${i}" &
done
wait

# Merge all 1..=N shards offline into one unified execution.json + metrics.json
lc merge \
  --input out/shard-1 --input out/shard-2 \
  --input out/shard-3 --input out/shard-4 \
  --out out/merged

# Diagnose & render normally from the merged run
lc diagnose --execution out/merged/execution.json --out out/diag
lc report --diagnosis out/diag/diagnosis.json --metrics out/merged/metrics.json --out out/report
```

- **Exact accounting & HDR percentile merging**: `lc run --shard i/N` conserves exact rate/iteration totals with strided globally unique `{{iter}}` IDs and writes compact sparse log-linear HDR histograms into `metrics.json`; `lc merge` adds histogram buckets (never averaging percentiles), requires a complete `1..=N` set from the same plan/group/window, and takes the **maximum** generator CPU/memory across shards per second so any single saturated worker still triggers `GENERATOR_SATURATED`.
