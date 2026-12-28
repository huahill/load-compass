# Changelog

All notable changes to LoadCompass are documented in this file.
Format inspired by [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed
- **Compile-Time HTML Report Templates (`askama`)**
  - Migrated top-level L0, L1–L3 diagnosis, and comparison HTML report layouts plus stylesheet from hardcoded string literals in `src/report.rs` into compile-time Askama templates (`templates/base.html`, `templates/report.css`, `templates/l0.html`, `templates/diagnosis.html`, `templates/comparison.html`), preserving the single standalone binary, zero-JS offline output, strict CSP, and automatic HTML escaping.

### Added
- **Unified Parameter & Mechanism Tuning Levers (`tuning_recommendations`)**
  - Framework-agnostic diagnosis engine (`src/diagnosis.rs`) covering five universal capacity tuning levers across L1–L3: `concurrency_sizing` (Little's Law + resource headroom ceiling for async worker / consumer pools, with `hold` guardrails when DB pools/CPU/memory/locks are constrained), `connection_pool` (DB pool saturation & HTTP Keep-Alive reuse), `batching_and_caching` (distributed trace `N+1` & duplicate-call consolidation), `gateway_and_timeout` (Ingress/gateway queueing), and `runtime_and_quota` (CFS CPU throttling, container limits, and GC pauses).
  - Surfaces quantified targets where mathematically derivable (`ASYNC_WORKER_CONCURRENCY_UNDERPROVISIONED`, `tune_async_worker_concurrency`, and the L2 Async Worker Concurrency Sizing card) alongside stop guardrails and typical config knobs in both English and Simplified Chinese Markdown & HTML reports.
- **Mechanism-Agnostic Experiment Parameter Snapshots & Compare Diff (`--param KEY=VALUE`)**
  - Repeatable sanitized `--param KEY=VALUE` flag on `lc run` and `lc diagnose` (rejecting sensitive/secret-looking keys and credentials) to record arbitrary service tuning parameters (`facts.runtime_params`) in `execution.json`, `diagnosis.json`, and HTML/Markdown reports.
  - Automatic `parameter_changes` diffing (`changed`, `added`, `removed`, `unchanged`) in `lc compare` (`comparison.json`, `comparison.md`, and `report.html`) without blocking comparability, closing the "diagnose → tune → compare" loop for any service-specific mechanism.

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
