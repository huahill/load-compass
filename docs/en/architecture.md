# LoadCompass Architecture, Stage Boundaries & Non-Goals

**English** | [简体中文](../zh-CN/architecture.md)

## Pipeline Overview

```mermaid
flowchart LR
    A["CLI (lc / loadcompass)"] --> B["L0: demo / observe / collect"]
    A --> C["L1-L3: plan (offline review)"]
    C --> D["L1-L3: quick / run [--shard i/N] / discover (native Rust engine)"]
    D --> M["merge (offline HDR histogram + 4-layer merge)"]
    D --> T["traces (read-only Tempo / Jaeger / Zipkin)"]
    D --> P["profile (read-only Pyroscope / pprof / folded stacks)"]
    B --> E["diagnose (offline 6-layer + DB/Cache/MQ/Runtime + Span + L2/L3)"]
    M --> E
    T --> E
    P --> E
    E --> F["report (zero-JS offline HTML)"]
    E --> G["compare (--mode regression | scaling)"]
    A --> H["mcp (read-only / offline stdio JSON-RPC 2.0 server)"]
```

## Module Map

| Responsibility | Module | Key Invariants |
| --- | --- | --- |
| CLI & Orchestration | `src/cli.rs`, `src/main.rs`, `src/bin/loadcompass.rs` | Stateless commands, new `0o700` output dirs only, unified exit-code contract, single native binary |
| L0 Parsing & Validation | `src/observations.rs` | Sanitized inputs, K8s quantity units, missing-sample preservation (never zero-filled) |
| L0 Live Read-Only Collection | `src/cluster.rs`, `src/prometheus.rs` | Authorized read-only queries, sidecar/Prometheus auto-filtering, multi-standard HTTP adapters, MySQL/PostgreSQL engine diagnostics |
| Middleware, Runtime & Gateway Profiles | `src/middleware.rs`, `src/signal_profiles.rs` | Environment-agnostic declarative PromQL signal profiles (`--signal-profile`), strict `{{scope}}` & zero-credential validation, built-in Redis, Kafka/RabbitMQ/RocketMQ, Elasticsearch/OpenSearch, MongoDB, Memcached, NGINX Ingress, Envoy, and Go/Node.js/Python/Rust/.NET runtimes |
| L1–L3 Plan Safety Review | `src/planning.rs` | Zero network/subprocess during review, `LC_*` env-only headers, L2/L3 isolation & topology gates, concurrent `workloads` & stateful `phases` |
| Native Load Engine, HTTP/2, HTTP/3, gRPC, SSE & WebSocket | `src/engine.rs`, `src/tls.rs`, `src/grpc.rs` | Built-in `tokio` + `hyper` + `quinn`/`h3` + `tokio-tungstenite` + unified pure-Rust `rustls` (`ring` + `webpki-roots` + OS roots + `--ca-cert`) constant-arrival-rate engine, HTTP/1.1 Keep-Alive, HTTP/2 ALPN/`h2c`, HTTP/3 QUIC multiplexing, zero-`protoc` gRPC unary framing, SSE streaming (TTFT & event accounting), WebSocket (`ws://`/`wss://` RTT), auto-converging warmup (`--warmup`), sanitized `error_breakdown`, W3C `traceparent` injection & slow `trace_id` capture, microsecond phase timing, real-time stop guards, misrouting/late-callback probes, drain, cleanup & residue check |
| Stepped Ceiling Discovery | `src/discover.rs` | Ascending stepped arrival rates with client guards plus live host CPU / Pod memory backpressure guards (`--telemetry-url` or `--kubeconfig`), Sweet Spot & Saturation Knee detection |
| Stateless Sharding & Offline HDR Merge | `src/merge.rs` | Exact rate/iteration conservation (`--shard i/N`), disjoint strided `{{iter}}` IDs, pure-Rust sparse log-linear HDR histograms (`< 0.4%` max relative error), complete `1..=N` merge, worst-shard (`max`) generator headroom preservation |
| Distributed Trace & CPU Profile Correlation | `src/tracing.rs`, `src/profiling.rs` | Read-only Tempo (OTLP JSON), Jaeger, Zipkin v2 span aggregation (`N+1` detection) and Pyroscope / `pprof -top` / folded-stack CPU hotspot summaries |
| Offline Diagnosis | `src/diagnosis.rs` | Pure offline 4-layer accounting, 6-layer elimination audit, DB/Cache/MQ/Gateway/Runtime & Span/Profile attribution, 5-lever framework-agnostic `tuning_recommendations` (including async queue fairness / starvation detection), L2 submit/terminal split, L3 hop bottleneck & retry-storm/backpressure attribution |
| Report, Regression, MCP & i18n | `src/report.rs`, `templates/*.html`, `templates/partials/*.html`, `templates/report.css`, `src/regression.rs`, `src/mcp.rs`, `src/i18n.rs` | Pure ViewModel builders in `src/report.rs` paired with compile-time Askama templates & partials (zero HTML-string layout builders), zero-JS CSP-locked HTML, 6-dimension regression & multi-replica scaling linearity audit (`--mode scaling`), strictly read-only/offline stdio MCP server (`lc mcp`), centralized `--lang en\|zh` localization |

---

## Stage Boundaries & Upgrade Gates (L0–L3)

LoadCompass separates performance engineering into four explicit verification levels so teams never mistake read-only snapshots or mocked tests for production capacity guarantees.

| Level | Question Answered | Acceptance Criteria | Conclusion Boundary |
| --- | --- | --- | --- |
| **L0 · Observe** | Where are resources spent under current traffic? | Reports target, source, revision, sampling step, valid sample coverage, and gaps; distinguishes snapshots, history, and synthetic demos. | Cannot infer maximum capacity or scaling factors. |
| **L1 · Read-Only Load** | Which read-only queries stay healthy at a target rate? | Reviewed plan runs within hard budgets; proves actual arrival rate, business accuracy, latency breakdown, 6-layer resource status, stop guards, and regression comparability. | Covers only the tested read-only query mix. |
| **L2 · Isolated Writes** | Can writes and async jobs complete, drain, and clean up safely? | Verifies 6-domain isolation, pre-flight misrouting rejection, submit vs. terminal completion, graceful drain, automatic cleanup, and zero residue. | Capacity behind mocked dependencies cannot be extrapolated. |
| **L3 · Full-Chain** | Where is the bottleneck across real cooperating services? | Traverses `>= 2` real isolated services with end-to-end correlation, late-callback rejection, hop-level bottleneck & retry-storm attribution, retries/restarts tracking, drain, and zero residue. | Explicitly discloses remaining mocks and production environment differences. |

### Stage Upgrade Gates

- **L0 → L1**: Complete offline plan review first. Remote non-production execution requires explicit host authorization, budgets, and active error-rate + staleness stop guards.
- **L1 → L2**: Prove credentials, database, cache, queue, scheduler, and external calls are isolated/mocked/blocked, misrouting is rejected, and cleanup leaves zero residue.
- **L2 → L3**: Replace mocks with real isolated services step by step (isolated sandboxes or header-routed shadow resources); verify missing-marker and late-callback rejection, consumer restarts, duplicate deliveries, and full-chain drain.

---

## Environment-Agnostic & Multi-Language Principle

- **Works in any runtime environment**: bare-metal Linux, VMs, Docker / Compose, or Kubernetes. Direct URL collection (`--telemetry-url`, `--backend-url`), declarative `--signal-profile` JSON, and stateless sharding (`--shard i/N` + `lc merge`) require zero Kubernetes dependency; Kubernetes Service Proxy integration is strictly optional.
- **Layers 1–5 are 100% language & framework agnostic**: generator headroom, HTTP/1.1 · HTTP/2 · HTTP/3 · gRPC · SSE · WebSocket phase timing (`blocked/connecting/tls/waiting/receiving`), container/host CPU/memory/throttling/network telemetry work identically for Java, Go, Node.js, Python, Rust, or .NET services.
- **Layer 6 follows standard-first auto-detection + declarative extension**: built-in standard PromQL conventions cover OpenTelemetry / Micrometer / Prometheus HTTP metrics, JVM/HikariCP, Go, Node.js, Python, Rust/Tokio, .NET, SQL databases, Redis, MQ brokers, search/NoSQL stores, and gateways — and any new stack can be added offline via `--signal-profile` JSON without recompiling `lc`.

## Trust Boundaries

- Offline commands (`demo`, `observe`, `plan`, `merge`, `diagnose`, `report`, `compare`, and `mcp`) perform zero remote load generation and zero cluster mutations.
- Online collection (`collect`, `traces`, `profile`) is strictly read-only and never invokes business endpoints or modifies cluster resources.
- Secrets referenced by `headers_from_env` (`LC_*`) stay in memory only and never enter generated artifacts.

## Key Design Decisions

| Decision | Rationale |
| --- | --- |
| **Stateless CLI & isolated output directories** | Works identically for local developers, CI pipelines, and AI agents with zero daemon or database overhead; sharded runs and cross-run comparisons consume explicit offline artifacts. |
| **Staged capability levels (L0–L3) with explicit gates** | Read-only observation never authorizes load or writes; L2/L3 require verifiable 6-domain isolation, pre-flight rejection probes, drain, and residue verification rather than a boolean flag. |
| **Single native Rust binary with built-in async load engine** | Eliminates Python, `k6`, and C OpenSSL runtime/build dependencies (unified `rustls` + `quinn`/`h3` + `hyper`) while giving direct microsecond control over TCP/QUIC/TLS/HTTP2/HTTP3/gRPC timing, smooth-weighted arrival scheduling, real-time stop guards, HDR histograms, and L2/L3 async lifecycle probes. |

## Explicit Non-Goals (Product Guardrails)

To keep LoadCompass sharp, trustworthy, and effortless to operate, the project intentionally avoids:

1. **No stateful control plane or embedded time-series database**: LoadCompass stays a stateless single-file CLI that reads existing telemetry and writes self-contained offline artifacts.
2. **No arbitrary scripting runtime inside plans**: Declarative, reviewable JSON specs keep pre-flight safety auditing deterministic; complex custom protocol scripting remains the domain of script-based engines such as `k6` or `Locust`.
3. **No unverified capacity claims**: LoadCompass prefers reporting `inconclusive` or `invalid_measurement` over extrapolating capacity from mocked dependencies, capped generators, or unverified `202 Accepted` responses.
