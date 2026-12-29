# LoadCompass Architecture

**English** | [简体中文](../zh-CN/architecture.md)

## Pipeline Overview

```mermaid
flowchart LR
    A["CLI (lc / loadcompass)"] --> B["L0: demo / observe / collect"]
    A --> C["L1-L3: plan (offline review)"]
    C --> D["L1-L3: run (native Rust engine + guards + W3C traceparent)"]
    D --> T["traces (read-only Tempo / Jaeger / Zipkin span aggregation)"]
    B --> E["diagnose (offline 6-layer + Span + L2/L3)"]
    D --> E
    T --> E
    E --> F["report (zero-JS offline HTML)"]
    E --> G["compare (6-dim regression gate)"]
```

## Module Map

| Responsibility | Module | Key Invariants |
| --- | --- | --- |
| CLI & Orchestration | `src/cli.rs`, `src/main.rs`, `src/bin/loadcompass.rs` | Stateless commands, new `0o700` output dirs only, exit-code contract, single native binary |
| L0 Parsing & Validation | `src/observations.rs` | Sanitized inputs, K8s quantity units, missing-sample preservation (never zero-filled) |
| L0 Live Read-Only Collection | `src/cluster.rs`, `src/prometheus.rs` | Authorized kubeconfig only, read-only K8s API + Prometheus proxy, multi-standard HTTP adapters |
| L1–L3 Plan Safety Review | `src/planning.rs` | Zero network/subprocess during review, `LC_*` env-only headers, L2/L3 isolation & topology gates |
| Native Load Engine & Guards | `src/engine.rs` | Built-in `tokio` + `hyper` + `native-tls` constant-arrival-rate engine, Keep-Alive pooling, W3C `traceparent` injection & slow `trace_id` capture, microsecond HTTP phase timing, real-time stop guards, misrouting/late-callback probes, drain, cleanup & residue check |
| Distributed Trace Aggregation | `src/tracing.rs` | Read-only K8s API Service Proxy or direct HTTP/HTTPS query for Tempo (OTLP JSON), Jaeger, and Zipkin v2; sanitized SQL/RPC span aggregation and `N+1` loop detection |
| Offline Diagnosis | `src/diagnosis.rs` | Pure offline 4-layer accounting, 6-layer elimination audit, internal Span bottleneck attribution (`TRACE_SPAN_BOTTLENECK`), 6-lever framework-agnostic `tuning_recommendations` (including async queue fairness / starvation detection), sanitized `--param` experiment snapshots, L2 submit/terminal split, L3 hop bottleneck attribution |
| Report, Regression & i18n | `src/report.rs`, `templates/*.html`, `templates/report.css`, `src/regression.rs`, `src/i18n.rs` | Compile-time Askama templates embedded in the single binary, zero-JS CSP-locked HTML, auto-escaped, 6-dimension comparability gate, `parameter_changes` tuning diff, centralized `--lang en\|zh` localization |

## Multi-Language & Observability Principle

- **Layers 1–5 are 100% language & framework agnostic**: generator headroom, HTTP phase timing (`blocked/connecting/tls/waiting/receiving`), K8s cAdvisor CPU/memory/CFS throttling/packet drops/restarts, and host node CPU work identically for Java, Go, Node.js, Python, Rust, or .NET services.
- **Layer 6 HTTP metrics follow standard-first auto-detection**: `src/prometheus.rs` automatically selects the highest-priority convention present in Prometheus: OpenTelemetry semantic conventions (`http_server_request_duration_seconds_*`) → Micrometer (`http_server_requests_seconds_*`) → generic Prometheus HTTP counters (`http_request_duration_seconds_*` / `http_requests_total`).
- **Runtime profiles evolve on verified demand**: JVM/HikariCP signals are built in; additional runtime profiles (Go, Node.js, Python) plug into capability probing and normalize into language-agnostic diagnostic signals as real services are verified.

## Trust Boundaries

- Offline commands (`demo`, `observe`, `plan`, `diagnose`, `report`, `compare`) perform zero network calls and spawn zero subprocesses.
- Online collection (`collect` and `traces`) is strictly read-only and never invokes business endpoints or mutates cluster resources.
- Secrets referenced by `headers_from_env` (`LC_*`) stay in memory only and never enter generated artifacts.

## Key Design Decisions

| Decision | Rationale |
| --- | --- |
| **Stateless CLI & isolated output directories** | Works identically for local developers, CI pipelines, and AI agents with zero daemon or database overhead; cross-run comparisons consume explicit historical artifacts. |
| **Staged capability levels (L0–L3) with explicit gates** | Read-only observation never authorizes load or writes; L2/L3 require verifiable 6-domain isolation, pre-flight rejection probes, drain, and residue verification rather than a boolean flag. |
| **Single native Rust binary with built-in async load engine** | Eliminates Python, `k6`, and OpenSSL runtime dependencies while giving direct microsecond control over TCP/TLS/TTFB/transfer timing, smooth-weighted arrival scheduling, real-time stop guards, and L2/L3 async lifecycle probes. |
