# LoadCompass Roadmap & Stage Boundaries

**English** | [简体中文](../zh-CN/roadmap.md)

LoadCompass separates performance engineering into four explicit verification levels so teams never mistake read-only snapshots or mocked tests for production capacity guarantees.

| Level | Question Answered | Acceptance Criteria | Conclusion Boundary |
| --- | --- | --- | --- |
| **L0 · Observe** | Where are resources spent under current traffic? | Reports target, source, revision, sampling step, valid sample coverage, and gaps; distinguishes snapshots, history, and synthetic demos. | Cannot infer maximum capacity or scaling factors. |
| **L1 · Read-Only Load** | Which read-only queries stay healthy at a target rate? | Reviewed plan runs within hard budgets; proves actual arrival rate, business accuracy, latency breakdown, 6-layer resource status, stop guards, and regression comparability. | Covers only the tested read-only query mix. |
| **L2 · Isolated Writes** | Can writes and async jobs complete, drain, and clean up safely? | Verifies 6-domain isolation, pre-flight misrouting rejection, submit vs. terminal completion, graceful drain, automatic cleanup, and zero residue. | Capacity behind mocked dependencies cannot be extrapolated. |
| **L3 · Full-Chain** | Where is the bottleneck across real cooperating services? | Traverses `>= 2` real isolated services with end-to-end correlation, late-callback rejection, hop-level bottleneck attribution, retries/restarts tracking, drain, and zero residue. | Explicitly discloses remaining mocks and production environment differences. |

## Stage Upgrade Gates

- **L0 → L1**: Complete offline plan review first. Remote non-production execution requires explicit host authorization, budgets, and active error-rate + staleness stop guards.
- **L1 → L2**: Prove credentials, database, cache, queue, scheduler, and external calls are isolated/mocked/blocked, misrouting is rejected, and cleanup leaves zero residue.
- **L2 → L3**: Replace mocks with real isolated services step by step; verify missing-marker and late-callback rejection, consumer restarts, duplicate deliveries, and full-chain drain.

---

## Release Evolution Roadmap

The `0.1.0` release ships the stateless single-binary engine, L0–L3 safety contracts, 6-layer elimination audit, database engine diagnostics (MySQL/PostgreSQL), distributed trace attribution (Tempo/Jaeger/Zipkin), native stepped ceiling discovery (`lc discover`) with live host/Pod backpressure guards, concurrent mixed workloads & stateful multi-phase ID handoff, zero-JS capacity-curve & Kubernetes sizing HTML reports, and `lc collect` auto-filtering / short-window sampling improvements. Future releases (`v0.2.0`–`v1.0.0`) expand middleware/runtime diagnostics, multi-replica/CI/MCP integration, cluster-scale sharding, and multi-arch distribution.

### Milestone Index (Agent-Ready Task Queue)

Each item below is scoped as an independently verifiable increment. When starting work, reference its ID (for example `M3.1`), preserve all schema/CLI backward compatibility, add offline synthetic tests under `tests/integration.rs`, and update both `docs/en/roadmap.md` and `docs/zh-CN/roadmap.md` upon completion.

| ID | Target | Item | Primary Modules | Offline Acceptance Gate | Status |
| --- | --- | --- | --- | --- | --- |
| `M2.1` | `v0.1.0` | `lc discover` stepped ceiling + live host/Pod backpressure guards | `src/cli.rs`, `src/discover.rs`, `src/engine.rs`, `src/cluster.rs`, `src/prometheus.rs` | Mock K8s/Prom stepped test stops safely on synthetic host CPU >= threshold & records knee | `[x]` |
| `M2.2` | `v0.1.0` | Concurrent mixed workloads (L1 + L2) & stateful phase ID handoff | `src/planning.rs`, `src/engine.rs`, `src/diagnosis.rs` | Loopback mixed read+write and `CREATE -> STOP -> DELETE` handoff with zero residue | `[x]` |
| `M2.3` | `v0.1.0` | Stepped capacity curve & K8s sizing summary card in HTML report | `src/report.rs`, `templates/discovery.html`, `src/i18n.rs`, `src/cli.rs` | Offline EN/ZH HTML renders sweet-spot, knee, and HA/HPA sizing table with zero JS | `[x]` |
| `M2.4` | `v0.1.0` | `lc collect` sidecar/Prometheus auto-filtering & short-window sampling | `src/cluster.rs`, `src/prometheus.rs`, `src/diagnosis.rs` | Multi-container Pod & multi-service monitoring mocks resolve cleanly without false `inconclusive` | `[x]` |
| `M3.1` | `v0.2.0` | Redis & MQ (`redis_exporter`, Kafka/RabbitMQ/RocketMQ) diagnostics | `src/middleware.rs`, `src/prometheus.rs`, `src/diagnosis.rs`, `src/report.rs` | Synthetic exporter fixtures trigger cache/MQ bottleneck attribution cleanly | `[x]` |
| `M3.2` | `v0.2.0` | Multi-language Layer 6 runtime signals (Go / Node.js / Python / Rust / .NET + custom) | `src/signal_profiles.rs`, `src/prometheus.rs`, `src/diagnosis.rs`, `src/report.rs` | Synthetic runtime PromQL fixtures classify GC / event-loop / worker saturation | `[x]` |
| `M3.3` | `v0.2.0` | Native HTTP/2 & gRPC load generation | `src/grpc.rs`, `src/planning.rs`, `src/engine.rs` | Loopback HTTP/2 & gRPC server tests preserve phase timing and W3C `traceparent` | `[x]` |
| `M3.4` | `v0.2.0` | Optional read-only CPU profiling summary (`pprof` / Pyroscope / folded stacks) | `src/profiling.rs`, `src/cli.rs`, `src/diagnosis.rs`, `src/report.rs` | Offline profile fixture attaches top hot functions when pure app CPU dominates | `[x]` |
| `M4.1` | `v0.3.0` | Multi-replica scaling linearity audit (`1 -> 2 -> N`) | `src/regression.rs`, `src/cli.rs`, `src/report.rs`, `templates/comparison.html` | Synthetic 1-vs-2 replica comparison flags sub-linear scaling & concurrency contention | `[x]` |
| `M4.2` | `v0.3.0` | Native MCP server mode (`lc mcp`) | `src/cli.rs`, `src/mcp.rs` | Offline stdio JSON-RPC integration test exercises `observe`/`plan`/`diagnose`/`compare` | `[ ]` |
| `M4.3` | `v0.3.0` | Turnkey GitHub Actions / GitLab CI regression gate templates | `examples/`, `docs/` | Synthetic compare workflow exits non-zero on regression and renders PR summary | `[ ]` |
| `M5.1` | `v0.4.0` | Stateless sharded load (`lc run --shard i/N`) & `lc merge` | `src/cli.rs`, `src/engine.rs`, `src/compare.rs` | Multi-shard offline merge matches single-run 4-layer accounting and percentile accuracy | `[ ]` |
| `M5.2` | `v0.4.0` | Progressive de-mocking & shadow-traffic L3 playbooks | `examples/`, `docs/`, `skills/load-compass/` | End-to-end synthetic L3 shadow-routing & retry-storm fixtures pass `lc plan`/`diagnose` | `[ ]` |
| `M6.1` | `v1.0.0` | `linux-arm64` / `macos-x86_64`, container image, `crates.io` / `krew` / `brew` | `.github/workflows/release.yml`, `Cargo.toml`, `Dockerfile`, `packaging/`, `xtask/` | Multi-arch release workflow & package metadata pass CI checks | `[x]` |

### `v0.1.0` (`M2.x`) — Safe Ceiling Discovery, Mixed Workloads & Capacity Sizing (Completed)

Focus: eliminate ad-hoc wrapper scripts when finding real service limits and turn stepped runs directly into actionable Kubernetes resource requests.

- **Native Stepped Discovery (`lc discover`) with Server-Side Backpressure Guards** (`M2.1`, completed):
  - Executes stepped arrival rates (`--rates 50,100,160,220`) with automatic **Sweet Spot** and **Saturation Knee** detection instead of relying solely on fixed static rate walls.
  - Pairs client-side guards (error rate, P95 latency, staleness) with live server/node backpressure guards (`--max-host-cpu-ratio`, `--max-pod-memory-ratio`) queried via `--telemetry-url` or Kubernetes Service Proxy (`--kubeconfig`).
- **Concurrent Mixed Workloads & Stateful Multi-Phase Lifecycles** (`M2.2`, completed):
  - Supports running concurrent `workloads` in a single plan and unified diagnosis report (for example L1 weighted read mixes alongside L2 async write streams, surfaced via `by_workload`).
  - Supports stateful sequential `phases` with `export_pool` / `from_pool` and `{{pool.<name>}}` ID handoff across lifecycle sequences (such as `CREATE → STOP → DELETE`) with unified drain, cleanup, residue verification, and `by_phase` breakdown.
- **Capacity Curve & Kubernetes Sizing Summary** (`M2.3`, completed):
  - Renders zero-JS inline SVG stepped throughput/latency and host/Pod resource curves in `lc discover` and `lc report --discovery`, automatically marking the **Sweet Spot** and **Saturation Knee**.
  - Generates an evidence-backed Kubernetes sizing table (Daily HA baseline vs. HPA peak `requests`/`limits`, HTTP QPS vs. business TPS mapping, and mock-dependency boundary disclosures).
- **`lc collect` Auto-Discovery & Short-Window Usability** (`M2.4`, completed):
  - Automatically filters well-known non-application sidecars (proxies, guards, exporters) and non-Prometheus-server / headless services during cluster discovery.
  - Supports shorter windows (`--minutes 2..120`, `--step-seconds 5..300`) with finer rate windows and eliminates false `SERVICE_COARSE_SAMPLING` (`inconclusive`) verdicts on healthy 45–60 s tiers at `step <= 15s`.

### `v0.2.0` (`M3.x`) — Middleware, Multi-Language Runtime & Protocol Breadth

Focus: broaden Layer 6 diagnostics beyond JVM + SQL databases and support modern RPC transports.

- **Cache & Message Queue Engine Diagnostics**:
  - Built-in zero-credential discovery and bottleneck attribution for **Redis** (`redis_exporter`: hit ratio, evictions, slowlog, memory fragmentation, blocked clients) and **message brokers** (Kafka, RabbitMQ, RocketMQ consumer lag, partition skew, broker I/O).
- **Multi-Language Runtime Signals**:
  - Auto-detect standard Prometheus runtime telemetry for **Go** (GC pauses, goroutines, scheduler latency), **Node.js** (event-loop lag, heap pressure), **Python** (worker pool queue depth), and **Rust** (Tokio task/worker metrics) alongside existing JVM/HikariCP support.
- **Native HTTP/2 & gRPC Load Generation**:
  - Extend the built-in `hyper` + `tokio` engine to support HTTP/2 multiplexing and gRPC unary/streaming calls while preserving microsecond phase timing and W3C trace propagation.
- **Optional Read-Only CPU Profiling Correlation**:
  - When Layer 6 isolates pure application CPU saturation with light SQL/RPC shares, optionally ingest read-only profile summaries (`pprof`, Async-Profiler, or Pyroscope) to pinpoint hot functions in the report.

### `v0.3.0` (`M4.x`) — Multi-Replica Audits, CI Gates & AI Agent Integration

Focus: make LoadCompass the default closed-loop performance verification tool for both CI pipelines and coding agents.

- **Multi-Replica Scaling Efficiency Audit (`1 → 2 → N` Replicas)**:
  - Compare single-replica and multi-replica runs to measure scaling linearity and surface concurrency defects that never trigger on a single Pod (such as unleased scheduled pollers, distributed lock contention, or shared hot-row locks).
- **Native MCP Server Mode (`lc mcp`)**:
  - Expose `observe`, `plan`, `discover`, `diagnose`, `traces`, and `compare` as Model Context Protocol tools so coding agents can autonomously run end-to-end "measure → isolate bottleneck → patch code → verify regression" loops under strict safety gates.
- **Turnkey CI/CD Regression Gates**:
  - Provide reusable GitHub Actions and GitLab CI templates powered by `lc compare` to post structured 6-layer diagnosis and parameter-diff summaries directly on pull/merge requests.

### `v0.4.0` (`M5.x`) — Cluster-Scale Sharded Load & Progressive Full-Chain L3

Focus: scale cleanly to multi-service and cluster-wide capacity exercises without introducing a stateful controller plane.

- **Stateless Sharded Load Generation (`lc run --shard i/N` + `lc merge`)**:
  - Run `N` parallel `lc` workers via a standard Kubernetes `Job` to generate multi-thousand to tens-of-thousands QPS across real Ingress controllers and multi-node deployments, then merge HDR latency histograms, 4-layer traffic accounting, and top slow traces offline via `lc merge` before running `lc diagnose` and `lc report`.
- **Progressive De-Mocking & Shadow-Traffic L3 Playbooks**:
  - Document and validate standard patterns for replacing downstream mocks hop by hop (isolated multi-service sandboxes and header-routed shadow databases/queues) with cross-service timeout, retry-storm, and backpressure attribution.

### `v1.0.0` — Cloud-Native Distribution & Stable Schema Contract

- **Full Multi-Architecture Binaries & Official Container Image**:
  - Ship prebuilt standalone binaries for `linux-x86_64`, `linux-arm64`, `macos-arm64`, `macos-x86_64`, and `windows-x86_64`, plus a minimal official container image (`ghcr.io/huahill/load-compass`) for zero-setup in-cluster execution.
- **Broad Package Manager Distribution**:
  - Publish to `crates.io` (with `cargo-binstall` metadata), `kubectl krew` (`kubectl lc`), Homebrew tap, Winget, Scoop, and Rustyard.
- **Stable JSON Schema v1 Guarantee**:
  - Freeze backward-compatible `plan`, `execution`, `summary`, `traces`, `diagnosis`, and `compare` schemas for external tooling integration.

---

## Explicit Non-Goals (Product Guardrails)

To keep LoadCompass sharp, trustworthy, and effortless to operate, the project intentionally avoids:

1. **No stateful control plane or embedded time-series database**: LoadCompass stays a stateless single-file CLI that reads existing cluster telemetry and writes self-contained offline artifacts.
2. **No arbitrary scripting runtime inside plans**: Declarative, reviewable JSON specs keep pre-flight safety auditing deterministic; complex custom protocol scripting remains the domain of script-based engines such as `k6` or `Locust`.
3. **No unverified capacity claims**: LoadCompass prefers reporting `inconclusive` or `invalid_measurement` over extrapolating capacity from mocked dependencies, capped generators, or unverified `202 Accepted` responses.
