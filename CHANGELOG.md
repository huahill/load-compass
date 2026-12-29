# Changelog

This file records notable changes to LoadCompass. It follows
[Keep a Changelog 2.0.0](https://keepachangelog.com/en/2.0.0/) and
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- Reorganized diagnosis HTML reports into a progressive 4-part layout (context,
  results & bottleneck isolation, optimization & retest plan, trends & reference
  details), collapsing cleared layers, uncollected trace samples, L2 isolation
  tables, and non-blocking follow-ups while labeling elimination layers explicitly.
- Migrated L0, L1–L3 diagnosis, and comparison HTML report layouts and styles to
  compile-time Askama templates (`templates/*.html`, `templates/report.css`) while
  keeping the single binary, zero-JS offline output, strict CSP, and auto-escaping.
- Raised the remote non-production L2 concurrency safety cap from 20 to 100 so
  async submit-and-poll tiers can sustain full arrival rates without client-side VU
  starvation.

### Fixed

- `lc plan` accepts ordinary business field names and colons in URIs without
  false positives and reports the specific reason for validation failures.
- Stopped labeling normal JVM waiting-state thread counts as external downstream
  I/O bottlenecks, aligned HikariCP high-utilization (>=80%, 0 pending) messaging
  between Layer 6 and tuning recommendations, raised the zero-pending DB pool
  worker-hold threshold from 70% to 85% so non-queuing pools do not mask
  background scheduling issues, and distinguished L2 async terminal failures from
  HTTP business assertion failures.

### Added

- Generic, zero-credential database engine diagnostics across MySQL/MariaDB
  (`mysqld_exporter`) and PostgreSQL (`postgres_exporter`): `lc collect`
  auto-discovers sidecar or standalone exporter metrics (normalized into full
  table/index scan rows/s, on-disk temp/filesort spills/s, row-lock wait ms/s,
  disk fsyncs/s, active connection ratio, deadlocks/s, and host `iowait`), and
  `lc diagnose` / `lc report` surface `DB_ENGINE_BOTTLENECK` with automatic
  cross-correlation to slow SQL spans from `lc traces`.
- `lc traces` now distinguishes unreachable/crashed tracing backends
  (`backend_status: "unreachable"` with sanitized `backend_error` and
  consecutive-failure short-circuiting) from empty lookups (`"empty"`);
  `lc diagnose` surfaces `TRACE_BACKEND_UNAVAILABLE` / `TRACES_NOT_FOUND`
  limitations and `lc report` prominently flags tracing-backend outages in the
  main report section instead of collapsing them as uncollected traces.
- L2/L3 async runs now capture slowest and timed-out end-to-end async
  completion `trace_id` samples (`completion_ms`, `terminal_ok`, `timed_out`)
  alongside slowest HTTP requests in `summary.slow_traces`; `lc traces` scales
  multi-step async span shares against total traced work and `lc report`
  annotates end-to-end async completion times on trace sample rows.
- L2/L3 async runs now record per-step queue fairness telemetry
  (`l2_metrics.async_fairness` and `terminal_timed_out`) tracking FIFO overtaking
  and completion spread; `lc diagnose` and `lc report` surface suspected unfair
  scheduling or task starvation directly via
  `ASYNC_QUEUE_STARVATION_OR_UNFAIR_SCHEDULING` and a dedicated
  `queue_scheduling` tuning lever.
- `lc diagnose` accepts repeatable `--dep-service NAME[:KIND][:MODE]=SUMMARY_JSON`
  flags (including `NAME:mock=SUMMARY_JSON` and inferred mock names) to align
  L0 `summary.json` telemetry of both real middleware/downstream Pods (such as
  MySQL, Redis, or MQ) and sandbox mock fixtures (such as WireMock) to the load
  window. Real dependency saturation surfaces as `DEPENDENCY_BOTTLENECK` ahead
  of secondary app-side symptoms, while saturated mock fixtures invalidate the
  measurement as `MOCK_DEPENDENCY_SATURATED` (`invalid_measurement`, retest
  action `relieve_mock_dependency_fixture`) instead of blaming the target
  service.
- `load.max_concurrency` in `lc plan` specs is now optional and auto-sized safely
  (accounting for L2/L3 async poll timeouts), with a non-blocking
  `MAX_CONCURRENCY_MAY_CAP_ASYNC` notice when an explicit value is too small.
- Reports show trace spans by endpoint. Diagnosis covers concurrency,
  connection pools, batching and caching, gateway timeouts, and runtime quotas.
  Worker sizing recommendations include resource guardrails.
- `lc run` and `lc diagnose` accept repeated sanitized `--param KEY=VALUE`
  snapshots. `lc compare` shows parameter changes separately from comparability.
- L2 and L3 support templated request headers. The examples include a Kubernetes
  sandbox with a write guard, mock services and cleanup, plus stepped load plans.

## [0.1.0] - 2026-12-27

### Added

- **Standalone Rust CLI & Built-In Native Async Load Engine**
  - Single-binary Rust executables (`lc` and `loadcompass`) powered by `tokio` + `hyper` + `native-tls` with zero Python, zero external `k6`, and zero external runtime dependencies (native macOS Security.framework & statically vendored OpenSSL on Linux).
  - Native constant-arrival-rate load engine (`src/engine.rs`) with HTTP/1.1 Keep-Alive connection pooling (default on, opt-out via `--no-keepalive`), microsecond HTTP phase timing (`blocked`, `connecting`, `tls_handshaking`, `sending`, `waiting` TTFB, `receiving`, total `duration`), smooth-weighted multi-endpoint scheduling, real-time stop guards, and cross-platform CI/Release workflows publishing standalone raw binaries for Linux (`x86_64`), macOS (`arm64`), and Windows (`x86_64`).
- **L0 Resource Baselines & Multi-Standard Observability**
  - `lc demo`, `lc observe`, and read-only `lc collect` (Kubernetes PodMetricsList snapshots and Prometheus range history via Kubernetes API service proxy).
  - Short-window Prometheus collection (`--minutes 5..120 --step-seconds 10..300`) with automatic backend diagnostics: historical container limits, CFS CPU throttling, Pod network packet drops, container restarts, anonymized host node CPU saturation, JVM/HikariCP runtime metrics, and capability probing.
  - Multi-standard HTTP metric auto-detection (OpenTelemetry semantic conventions, Micrometer / Spring Boot, generic Prometheus HTTP counters) producing sanitized read-only endpoint traffic shares and suggested L1 mix weights.
- **L1 Read-Only Load Planning, Guarded Execution & Layered Diagnosis**
  - **L1.1 (`lc plan`)**: offline safety review for read-only specs, explicit `LC_*` runtime auth headers (`headers_from_env`, zero credential persistence), and optional deterministic smooth-weighted multi-endpoint mixes (`selection: "weighted"`).
  - **L1.2–L1.3 (`lc run`)**: loopback-by-default native async execution with explicit non-production `--allow-remote-host` gate, real-time stop guards (`--max-error-rate`, `--max-stale-seconds`, `--max-p95-latency-ms`, `--stop-file`, Ctrl+C, timeout), and automatic W3C `traceparent` header injection + Top-N slow-request `trace_id` capture (opt-out via `--no-trace-w3c`).
  - **Distributed Tracing (`lc traces`)**: read-only trace collection from Grafana Tempo (OTLP JSON), Jaeger, or Zipkin v2 via Kubernetes API Service Proxy (zero port-forwarding) or direct `--backend-url`, aggregating sanitized SQL / downstream RPC spans and flagging `N+1` call loops.
  - **L1.4 (`lc diagnose`)**: pure-offline 4-layer traffic accounting (planned / arrived / HTTP / request-and-iteration business), HTTP phase timing breakdown, 6-layer elimination audit (`generator`, `network_tls`, `payload_transfer`, `pod_resources`, `host_node`, `app_runtime_and_dependencies`), optional `--traces` internal Span bottleneck attribution (`TRACE_SPAN_BOTTLENECK`), per-step latency breakdown, and distortion counterexamples.
  - **L1.5 (`lc report` & `lc compare`)**: widescreen zero-JS, CSP-locked offline HTML diagnosis reports (Hero Bottleneck Spotlight, core KPI cards, normalized latency breakdown bar, internal Trace Span breakdown with collapsible slow `trace_id` samples, 6-layer elimination cards, highlighted prioritized action cards, trend charts, collapsible audit appendix) and 6-dimension comparability gate for cross-run regression detection.
- **L2 Isolated Write & Async Task Verification**
  - Explicit `level: "L2"` schema with 6-domain isolation contract (`credentials`, `database`, `cache`, `queue`, `scheduler`, `external_calls`), declarative JSON body placeholders, response field extraction, and async status polling with optional cancel.
  - Pre-flight misrouting probe (verifies unmarked writes are rejected before sending load), submit vs. terminal completion metrics, `--max-terminal-failure-rate` auto-stop guard, graceful drain, automatic cleanup, and zero-residue verification.
  - L2 diagnosis counterexamples (`MISROUTING_PROBE_FAILED`, `SUBMIT_OK_TERMINAL_FAILED`, `DRAIN_INCOMPLETE`, `CLEANUP_FAILED`, `RESIDUE_DETECTED`, `ISOLATED_MOCK_DEPENDENCY`) and HTML lifecycle verification panel.
- **L3 Multi-Service Full-Chain Verification**
  - Explicit `level: "L3"` schema with multi-service topology contract (`>= 2` `real_isolated` services, blocking `shared`/`unknown`), per-iteration `X-LoadCompass-Trace` correlation propagation, pre-flight late-callback rejection probe, post-drain hop trace collection, and production environment difference disclosure.
  - Multi-service hop bottleneck attribution (`CHAIN_HOP_BOTTLENECK`), retry/duplicate/consumer-restart resilience tracking, multi-color end-to-end stacked latency bar in HTML reports, and topology drift rejection in `lc compare`.
- **Documentation & Governance**
  - Bilingual English-first `README.md` & `README.zh-CN.md`, language-grouped `docs/en/` & `docs/zh-CN/` (`guide.md`, `architecture.md`, `roadmap.md`), `SECURITY.md`, `CHANGELOG.md`, `LICENSE` (Apache-2.0), and synthetic example suites (`examples/`).
  - Automatic OS/shell locale detection for Markdown & HTML report output (`--lang` > `LC_LANG` > POSIX locale env vars > OS preferred locale > `en`).

[Unreleased]: https://github.com/huahill/load-compass/compare/4d935d14a38944fd66a6714f2cd28f0b9d6107f7...main
[0.1.0]: https://github.com/huahill/load-compass/commit/4d935d14a38944fd66a6714f2cd28f0b9d6107f7
