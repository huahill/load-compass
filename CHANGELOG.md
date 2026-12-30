# Changelog

This file records notable changes to LoadCompass. It follows
[Keep a Changelog 2.0.0](https://keepachangelog.com/en/2.0.0/) and
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- Upgraded the release pipeline (`.github/workflows/release.yml`) to build all
  five standalone targets (`linux-x86_64`, `linux-arm64` via `ubuntu-24.04-arm`,
  `macos-x86_64`, `macos-arm64` via `macos-15-intel` Universal SDK
  cross-compilation to avoid `macos-latest` arm64 runner queue timeouts, and
  `windows-x86_64`) with SHA256 checksums and Build Provenance attestations.

### Added

- Added official multi-arch container image builds (`Dockerfile` and
  `Dockerfile.release`, publishing `ghcr.io/huahill/load-compass` for
  `linux/amd64` and `linux/arm64` with Build Provenance attestations on tagged
  releases).
- Added `cargo-binstall` metadata in `Cargo.toml`, package manager manifest
  templates (`packaging/homebrew/load-compass.rb.tmpl`,
  `packaging/krew/lc.yaml.tmpl`, `packaging/scoop/load-compass.json.tmpl`), and
  pure-Rust `cargo xtask dist check` / `cargo xtask dist render` automation.

## [0.1.0] - 2026-12-30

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
- `lc collect` accepts short history windows (`--minutes 2..120`,
  `--step-seconds 5..300`), automatically skips well-known non-application
  sidecar containers (proxies, exporters, guards, log shippers) and
  non-Prometheus-server or headless Services during discovery, and uses finer
  rate windows (`1m`/`2m`) on short ranges.
- `lc diagnose` avoids false `SERVICE_COARSE_SAMPLING` (`inconclusive`)
  verdicts on healthy 45–60 s windows with complete resource coverage at
  `step <= 15s`, while preserving the guard for genuinely coarse or gapped
  samples.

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

- **Standalone Rust CLI & Built-In Native Async Load Engine**
  - Single-binary Rust executables (`lc` and `loadcompass`) powered by `tokio` + `hyper` + `native-tls` with zero Python, zero external `k6`, and zero external runtime dependencies (native macOS Security.framework & statically vendored OpenSSL on Linux).
  - Native constant-arrival-rate load engine (`src/engine.rs`) with HTTP/1.1 Keep-Alive connection pooling (default on, opt-out via `--no-keepalive`), microsecond HTTP phase timing (`blocked`, `connecting`, `tls_handshaking`, `sending`, `waiting` TTFB, `receiving`, total `duration`), smooth-weighted multi-endpoint scheduling, real-time stop guards, and cross-platform CI/Release workflows publishing standalone raw binaries for Linux (`x86_64`), macOS (`arm64`), and Windows (`x86_64`).
- **Native Stepped Ceiling Discovery (`lc discover`) & Capacity Sizing Reports (`lc report --discovery`)**
  - Step automatically through ascending arrival rates (`--rates 50,100,160,220`) with client guards plus live server/node backpressure guards (`--max-host-cpu-ratio`, `--max-pod-memory-ratio`) queried via `--telemetry-url` or Kubernetes Service Proxy (`--kubeconfig`), automatically stopping at saturation knees and writing per-tier artifacts, `discovery.json`, `discovery.md`, and zero-JS `report.html`.
  - Zero-JS offline EN/ZH discovery HTML reports (`templates/discovery.html`, also renderable via `lc report --discovery <discovery.json>`) with inline SVG throughput/P95 and host/Pod resource curves, Sweet Spot & Saturation Knee markers, HTTP QPS vs. business TPS mapping, evidence-backed Daily HA and HPA sizing recommendations, and mock-dependency boundary disclosures.
- **L0 Resource Baselines & Multi-Standard Observability**
  - `lc demo`, `lc observe`, and read-only `lc collect` (Kubernetes PodMetricsList snapshots and Prometheus range history via Kubernetes API service proxy).
  - Short-window Prometheus collection (`--minutes 2..120 --step-seconds 5..300`) with automatic sidecar/Prometheus-service filtering and backend diagnostics: historical container limits, CFS CPU throttling, Pod network packet drops, container restarts, anonymized host node CPU saturation, JVM/HikariCP runtime metrics, and capability probing.
  - Multi-standard HTTP metric auto-detection (OpenTelemetry semantic conventions, Micrometer / Spring Boot, generic Prometheus HTTP counters) producing sanitized read-only endpoint traffic shares and suggested L1 mix weights.
  - Generic, zero-credential database engine diagnostics across MySQL/MariaDB (`mysqld_exporter`) and PostgreSQL (`postgres_exporter`): `lc collect` auto-discovers sidecar or standalone exporter metrics (normalized into full table/index scan rows/s, on-disk temp/filesort spills/s, row-lock wait ms/s, disk fsyncs/s, active connection ratio, deadlocks/s, and host `iowait`), and `lc diagnose` / `lc report` surface `DB_ENGINE_BOTTLENECK` with automatic cross-correlation to slow SQL spans from `lc traces`.
- **L1 Read-Only Load Planning, Guarded Execution & Layered Diagnosis**
  - **L1.1 (`lc plan`)**: offline safety review for read-only specs, explicit `LC_*` runtime auth headers (`headers_from_env`, zero credential persistence), optional `load.max_concurrency` with safe auto-sizing (`MAX_CONCURRENCY_MAY_CAP_ASYNC` notice when undersized), and optional deterministic smooth-weighted multi-endpoint mixes (`selection: "weighted"`).
  - **L1.2–L1.3 (`lc run`)**: loopback-by-default native async execution with explicit non-production `--allow-remote-host` gate, real-time stop guards (`--max-error-rate`, `--max-stale-seconds`, `--max-p95-latency-ms`, `--stop-file`, Ctrl+C, timeout), repeatable sanitized `--param KEY=VALUE` snapshots, and automatic W3C `traceparent` header injection + Top-N slow-request `trace_id` capture (opt-out via `--no-trace-w3c`).
  - **Distributed Tracing (`lc traces`)**: read-only trace collection from Grafana Tempo (OTLP JSON), Jaeger, or Zipkin v2 via Kubernetes API Service Proxy (zero port-forwarding) or direct `--backend-url`, distinguishing unreachable/crashed backends (`backend_status: "unreachable"`, `TRACE_BACKEND_UNAVAILABLE`) from empty lookups (`"empty"`, `TRACES_NOT_FOUND`), aggregating sanitized SQL / downstream RPC spans by endpoint, and flagging `N+1` call loops.
  - **L1.4 (`lc diagnose`)**: pure-offline 4-layer traffic accounting (planned / arrived / HTTP / request-and-iteration business), HTTP phase timing breakdown, 6-layer elimination audit (`generator`, `network_tls`, `payload_transfer`, `pod_resources`, `host_node`, `app_runtime_and_dependencies`), optional `--traces` internal Span bottleneck attribution (`TRACE_SPAN_BOTTLENECK`), repeatable `--dep-service NAME[:KIND][:MODE]=SUMMARY_JSON` telemetry alignment (`DEPENDENCY_BOTTLENECK` vs `MOCK_DEPENDENCY_SATURATED`), 5-lever tuning recommendations with resource guardrails, per-step/per-workload/per-phase breakdowns, and distortion counterexamples.
  - **L1.5 (`lc report` & `lc compare`)**: widescreen zero-JS, CSP-locked offline HTML diagnosis reports (Hero Bottleneck Spotlight, core KPI cards, normalized latency breakdown bar, internal Trace Span breakdown by endpoint with collapsible slow `trace_id` samples, 6-layer elimination cards, highlighted prioritized action cards, trend charts, collapsible audit appendix) and 6-dimension comparability gate with separate parameter-diff display for cross-run regression detection.
- **L2 Isolated Write, Mixed Workloads & Stateful Multi-Phase Verification**
  - Explicit `level: "L2"` schema with 6-domain isolation contract (`credentials`, `database`, `cache`, `queue`, `scheduler`, `external_calls`), declarative JSON body placeholders, templated request headers, response field extraction, and async status polling with optional cancel.
  - Concurrent mixed workloads (`workloads`, for example L1 weighted read mixes alongside L2 async write streams with `by_workload` metrics) and sequential stateful multi-phase lifecycles (`phases` with `export_pool` / `from_pool` and `{{pool.<name>}}` ID handoff across `CREATE -> STOP -> DELETE` with `by_phase` metrics).
  - Pre-flight misrouting probe (verifies unmarked writes are rejected before sending load), submit vs. terminal completion metrics, slowest and timed-out end-to-end async `trace_id` sampling, per-step queue fairness telemetry (`l2_metrics.async_fairness`, `ASYNC_QUEUE_STARVATION_OR_UNFAIR_SCHEDULING`), `--max-terminal-failure-rate` auto-stop guard, graceful drain, automatic cleanup, and zero-residue verification.
  - L2 diagnosis counterexamples (`MISROUTING_PROBE_FAILED`, `SUBMIT_OK_TERMINAL_FAILED`, `DRAIN_INCOMPLETE`, `CLEANUP_FAILED`, `RESIDUE_DETECTED`, `ISOLATED_MOCK_DEPENDENCY`) and HTML lifecycle verification panel.
- **L3 Multi-Service Full-Chain Verification**
  - Explicit `level: "L3"` schema with multi-service topology contract (`>= 2` `real_isolated` services, blocking `shared`/`unknown`), per-iteration `X-LoadCompass-Trace` correlation propagation, pre-flight late-callback rejection probe, post-drain hop trace collection, and production environment difference disclosure.
  - Multi-service hop bottleneck attribution (`CHAIN_HOP_BOTTLENECK`), retry/duplicate/consumer-restart resilience tracking, multi-color end-to-end stacked latency bar in HTML reports, and topology drift rejection in `lc compare`.
- **Documentation & Governance**
  - Bilingual English-first `README.md` & `README.zh-CN.md`, language-grouped `docs/en/` & `docs/zh-CN/` (`guide.md`, `architecture.md`, `roadmap.md`), `SECURITY.md`, `CHANGELOG.md`, `LICENSE` (Apache-2.0), and synthetic example suites (`examples/`, including a Kubernetes L2 sandbox kit with write guard, mock services, cleanup harness, and stepped load plans).
  - Automatic OS/shell locale detection for Markdown & HTML report output (`--lang` > `LC_LANG` > POSIX locale env vars > OS preferred locale > `en`).

[Unreleased]: https://github.com/huahill/load-compass/compare/v0.1.0...main
[0.1.0]: https://github.com/huahill/load-compass/compare/4d935d14a38944fd66a6714f2cd28f0b9d6107f7...v0.1.0
