# Changelog

This file records notable changes to LoadCompass. It follows
[Keep a Changelog 2.0.0](https://keepachangelog.com/en/2.0.0/) and
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- Multi-scenario executive summary reports (`templates/suite.html`) now highlight table metric cells against each scenario's `criteria` thresholds—marking breached P95 latency, business/terminal failure rates, CPU/memory limit overruns, and OOM in bold red (`bad`), and approaching limits or arrival-rate shortfalls in amber (`warn`).

### Fixed

- Fixed multi-scenario executive summary aggregation and badge mapping to recognize `threshold_breached` verdicts (matching `lc diagnose` output) as breached (`bad` / `bottlenecks`) instead of falling back to `inconclusive`.

## [0.4.1] - 2027-01-01

### Added

- Multi-scenario executive summary reports (`lc report --diagnosis [Label=]<diag.json>... [--title <heading>] [--prod-replicas <N>] [--user-rpm <M>]` and `lc_report` MCP `diagnoses` array): aggregates multiple offline `diagnosis.json` files into a zero-JS, screenshot-friendly EN/ZH executive one-pager (`templates/suite.html` + `suite.json`) featuring an automatic or custom title, overall verdict, side-by-side scenario table with CPU/memory peaks and latency, transparent replica and concurrent-user estimates, explicit isolation/mocked-dependency disclosures, and a collapsed engineering details drawer.

## [0.4.0] - 2026-12-31

### Changed

- `lc quick` now accepts a positional `<URL>` argument (in addition to `--url <URL>`) and short flags `-r`/`--rate`, `-d`/`--duration`, `-c`/`--max-concurrency`, `-p`/`--protocol`, and `-o`/`--out` for true one-line terminal probes, and prints a structured EN/ZH summary card.
- `lc run` and `lc diagnose` now surface exact sanitized validation reasons (such as which remote non-production cap was exceeded or which `target.service`/`environment`/`revision` mismatched `deployment.revision`) instead of generic catch-all error strings.
- `lc collect` Prometheus auto-discovery now recognizes `prometheus-server` selectors/names when a Service omits `metadata.labels`, and lists candidate port-9090 Service names in error messages when manual `--prom-service` selection is needed.

### Fixed

- Threaded custom `--ca-cert` `TlsContext` into all L2/L3 lifecycle HTTP helpers (`misrouting_probe`, `late_callback_probe`, `cleanup`, `residue_check`, and `collect_chain_traces`) so L2/L3 runs against internal non-production HTTPS endpoints with custom CAs no longer fail pre-flight probes with `UnknownIssuer`.
- Updated the GitHub Actions regression gate template (`examples/ci/github-actions-regression.yml`) from `LC_VERSION: "0.1.0"` to `"0.3.0"` so the verified `.tar.gz` release archive downloads cleanly, and synchronized stale references across `README`, `docs/`, `SECURITY.md`, and `skills/load-compass/`.

## [0.3.0] - 2026-12-30

### Changed

- Unified the TLS stack onto pure-Rust `rustls` (`ring` + `webpki-roots` + OS `rustls-native-certs`) across HTTP/1.1, HTTP/2, gRPC, HTTP/3, SSE, and WebSocket, removing `native-tls` and vendored Linux C OpenSSL (`openssl-sys` / `openssl-src`) completely while preserving strict certificate verification.
- Updated `Dockerfile` builder stage from `rust:1.85-bookworm` to `rust:1-bookworm` to keep container builds aligned with current `Cargo.lock` crate MSRVs.
- Made `--out <dir>` optional on `lc quick`: omitting `--out` prints RPS, P50/P95/P99 latency, error/business success rates, and SSE/WebSocket summaries directly to the terminal without writing files to disk.

### Added

- Native HTTP/3 (QUIC) load generation (`quinn` + `h3`): scenarios, steps, workloads, and phases now accept `"protocol": "http3"`, and `lc quick` accepts `--protocol http1|http2|http3`, with pre-flight `https://` enforcement, multiplexed QUIC connection reuse, microsecond phase timing, and W3C `traceparent` propagation.
- Optional `--ca-cert <PEM>` flag on `lc quick`, `lc run`, and `lc discover` to trust custom/internal non-production CA certificates via `rustls` without ever disabling TLS certificate verification.
- Sanitized transport/TLS/HTTP error breakdown (`summary.error_breakdown` in `execution.json`, preserved across `lc merge`, printed on `stderr` unless `-q/--quiet`, and rendered in EN/ZH `diagnosis.md` and offline `report.html`) so handshake alerts, certificate errors, timeouts, and HTTP `4xx`/`5xx` failures surface immediately with actionable hints.
- Automatic steady-state convergence warmup (`load.warmup: true`, `lc quick --warmup`, `lc run --warmup`): runs bounded pre-measurement warmup (`min 2s`, adaptive cap `6–20s`) until consecutive 2s P95 windows stabilize within `15%`, cleanly excluding warmup traffic from steady-state metrics while recording `warmup` audit metadata; when disabled, `lc diagnose` and `lc report` automatically detect opening cold-start spikes and suggest enabling `--warmup`.
- Native pure-Rust SSE streaming (`"protocol": "sse"`, `lc quick --protocol sse`): supports `GET` and L1 read-only `POST` streaming endpoints (such as LLM `/v1/chat/completions`), measuring TTFT (Time-To-First-Event), event counts, stream completion rate (`summary.sse_metrics`), `sse_max_events`, `sse_done_marker` (default `"[DONE]"`), and `sse_events_min` assertions.
- Native pure-Rust WebSocket load generation (`"protocol": "websocket"`, `lc quick --protocol websocket`): supports `ws://` and `wss://` over the unified `rustls` stack (with `--ca-cert`), configurable multi-round exchanges (`ws_messages`), message RTT, connection completion rate (`summary.websocket_metrics`), and `status: 101` / JSON / substring assertions.

## [0.2.0] - 2026-12-30

### Security

- Narrowed `.github/workflows/release.yml` top-level token permissions to `contents: read` (granting write/attestation permissions strictly to `publish` and `publish-container` jobs) and HTML-escaped trace backend names and L0 gap labels in offline HTML reports.

### Changed

- Switched release artifacts to standard compressed archives (`lc-linux-x86_64.tar.gz`, `lc-linux-arm64.tar.gz`, `lc-macos-x86_64.tar.gz`, `lc-macos-arm64.tar.gz`, `lc-windows-x86_64.zip` bundling `LICENSE` and `README.md`) and changed `[profile.release]` from `opt-level = "z"` to `opt-level = 3` for higher throughput and cleaner antivirus compatibility.

### Fixed

- Used a `150s` jitter-safe minimum PromQL `rate()` window for short-range `lc collect --minutes` and live `lc discover` telemetry queries so clusters with 30–60 s cAdvisor/node scrape intervals no longer return empty or single-tick-gapped CPU/throttling series at `--step-seconds 10..15`.
- Added baseline `requests_per_sec` and `active_connections` signals to the built-in `nginx-ingress` gateway profile so healthy NGINX Ingress controllers with zero `5xx`/`429` counters are still discovered and summarized in `gateway_engines`.
- Validated remote authorized rate/concurrency/request caps against each shard's effective slice when running `lc run --shard i/N --allow-remote-host`, while preserving the unsharded remote caps and total hard ceilings.

### Added

- Progressive de-mocking & shadow-traffic L3 playbook and cross-service retry-storm attribution (`M5.2`): added per-hop timeout (`timeout`/`504`) and backpressure (`backpressure`/`429`/`503`) tracking plus dedicated `CHAIN_RETRY_STORM` diagnosis hypotheses in EN/ZH, along with environment-agnostic synthetic fixtures and playbooks under `examples/l3-progressive-democking/` (`l3-shadow-routing.example.json`, `retry-storm-synthetic/`, `README.md`, `README.zh-CN.md`) and updated `docs/` and `skills/load-compass/references/l2-l3-playbook.md`.
- Stateless horizontal sharded load generation and offline HDR merge (`M5.1`): `lc run --shard i/N [--run-group <id>]` partitions arrival rates, concurrency, mixed workloads, and stateful phases with exact total conservation, globally disjoint strided `{{iter}}` IDs, and compact sparse log-linear HDR latency histograms in `metrics.json`; `lc merge --input <dir|execution.json>... --out <dir>` validates shard completeness (`1..=N`), comparability, and window overlap, merges 4-layer traffic accounting, HDR percentiles, slow traces, L2/L3 lifecycles, and worst-shard (`max`) generator headroom so merged runs feed directly into `lc diagnose`, `lc report`, and `lc compare` across bare-metal, VM, Docker Compose, or Kubernetes workers.
- Turnkey CI/CD performance regression gate templates (`M4.3`): added loopback-safe, least-privilege GitHub Actions (`examples/ci/github-actions-regression.yml`) and GitLab CI (`examples/ci/gitlab-ci-regression.yml`) templates powered by `lc plan` -> `lc run` -> `lc diagnose` -> `lc compare`, automatically uploading offline HTML/JSON artifacts, posting sticky PR/MR `comparison.md` summaries, and failing jobs non-zero (`exit 3`) on regressions or sub-linear scaling.
- Native stdio JSON-RPC 2.0 MCP server mode (`M4.2`): `lc mcp` exposes strictly offline/read-only analysis tools (`lc_demo`, `lc_observe`, `lc_plan`, `lc_diagnose`, `lc_report`, `lc_compare`, `lc_profile`) for coding agents without ever exposing remote load generation (`run`/`discover`) or cluster mutations, enforcing new `0o700` output directories and clean JSON-RPC 2.0 notification/error semantics.
- Multi-replica horizontal scaling linearity audit (`M4.1`): `lc compare --mode scaling` compares `1 -> 2 -> N` replica runs on the same revision and per-replica quota, computing throughput gain, scaling efficiency (`scaling_linear` >= 85% vs `scaling_sublinear`), P95 tail amplification, per-core CPU efficiency, and multi-replica concurrency contention signals (`SUBLINEAR_THROUGHPUT`, `TAIL_LATENCY_AMPLIFICATION`, `CONFLICT_OR_ERROR_AMPLIFICATION`, `DB_LOCK_AMPLIFICATION`, `CPU_EFFICIENCY_DROP`) across JSON, Markdown, and zero-JS EN/ZH HTML reports.
- Optional read-only CPU profiling summary correlation (`M3.4`): new `lc profile` command parses offline Pyroscope Flamebearer JSON, `pprof -top` text, folded/collapsed stacks (Async-Profiler / `perf` / `cargo-flamegraph` / `py-spy`), or normalized `profile.json`—and supports read-only historical Pyroscope queries via `--backend-url` (any environment) or `--kubeconfig` Service Proxy; `lc diagnose --profile <profile.json>` attaches top hot functions (`CPU_PROFILE_HOTSPOT`) and safe EN/ZH HTML rankings when pure application CPU dominates.
- Native HTTP/2 multiplexing and zero-`protoc` gRPC unary load generation (`M3.3`): scenarios and steps accept optional `"protocol": "http1" | "http2" | "grpc"` (default `"http1"`), supporting TLS ALPN `h2` and plaintext `h2c` multiplexing, 5-byte gRPC wire framing (`body_base64` raw Protobuf or `application/grpc+json`), HTTP/2 Trailers `grpc-status` assertions (`{"kind": "grpc_status", "equals": 0}`), microsecond phase timing, W3C `traceparent` propagation, and all existing L1/L2/L3 safety gates.
- Multi-language Layer 6 runtime diagnostics (`M3.2`) built on the same declarative signal profile engine (`--signal-profile`): auto-detects and classifies Go (GC pause & goroutine growth), Node.js (event-loop lag & V8 heap), Python (GC, FD usage, in-progress requests), Rust/Tokio (worker busy ratio, global queue depth, task poll latency), and .NET (GC pause & ThreadPool queue) into `RUNTIME_BOTTLENECK` attributions and safe EN/ZH HTML subchecks, while clearing false `jvm_runtime` blind-spot warnings on non-JVM services.
- Zero-credential cache and message queue engine diagnostics (`M3.1`) plus a unified environment-agnostic declarative signal profile engine (`lc collect --signal-profile <file.json>` supporting `kind: "middleware" | "runtime" | "gateway"`): built-in coverage now includes Redis (`redis_exporter`), Kafka / RabbitMQ / RocketMQ, Elasticsearch / OpenSearch, MongoDB, Memcached, NGINX Ingress, and Envoy, with strict `{{scope}}` / zero-credential validation, `CACHE_ENGINE_BOTTLENECK`, `MQ_ENGINE_BOTTLENECK`, `MIDDLEWARE_ENGINE_BOTTLENECK`, and `GATEWAY_ENGINE_BOTTLENECK` hypotheses, tuning cards, and safe EN/ZH HTML subchecks.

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

- **Standalone Rust CLI, Built-In Native Async Load Engine & Multi-Arch Distribution**
  - Single-binary Rust executables (`lc` and `loadcompass`) powered by `tokio` + `hyper` + `native-tls` with zero Python, zero external `k6`, and zero external runtime dependencies.
  - Native constant-arrival-rate load engine (`src/engine.rs`) with HTTP/1.1 Keep-Alive connection pooling (`--no-keepalive`), microsecond HTTP phase timing (`blocked`, `connecting`, `tls_handshaking`, `sending`, `waiting` TTFB, `receiving`, total `duration`), smooth-weighted multi-endpoint scheduling, real-time stop guards, and live TTY progress output on `stderr` (opt-out via `-q`/`--quiet`).
  - Zero-spec guarded read-only HTTP probe (`lc quick --url <URL>`) strictly limited to `GET`/`HEAD`, supporting `body_non_empty`, `body_contains`, and `json_type` assertions, enforcing identical loopback/non-prod remote gates, and writing standard `plan.json`, `execution.json`, and `metrics.json` artifacts.
  - Five-platform release pipeline (`linux-x86_64`, `linux-arm64`, `macos-arm64`, `macos-x86_64`, `windows-x86_64`) with `SHA256SUMS.txt` and GitHub Build Provenance attestations, official multi-arch container images (`ghcr.io/huahill/load-compass` for `linux/amd64` + `linux/arm64`), `cargo-binstall` metadata, rendered Homebrew / `kubectl krew` / Scoop manifests, and pure-Rust `cargo xtask dist check` / `render`.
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

[Unreleased]: https://github.com/huahill/load-compass/compare/v0.4.1...main
[0.4.1]: https://github.com/huahill/load-compass/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/huahill/load-compass/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/huahill/load-compass/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/huahill/load-compass/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/huahill/load-compass/compare/4d935d14a38944fd66a6714f2cd28f0b9d6107f7...v0.1.0
