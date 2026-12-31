# LoadCompass

**English** | [简体中文](README.zh-CN.md)

[![Changelog](https://img.shields.io/badge/Keep_a_Changelog-2.0.0-E05735)](CHANGELOG.md)
[![Rust 1.80+](https://img.shields.io/badge/rust-1.80%2B-orange.svg)](#compatibility)
[![Single Native Binary](https://img.shields.io/badge/runtime%20deps-0%20(native%20engine)-brightgreen.svg)](#compatibility)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

> **Evidence-driven performance baselines, HTTP/1.1 · HTTP/2 · HTTP/3 · gRPC · SSE · WebSocket load testing, stateless sharding, and 6-layer bottleneck isolation — in a single standalone Rust binary for bare-metal, VMs, Docker, and Kubernetes.**

---

## What Is LoadCompass?

LoadCompass (`lc` / `loadcompass`) is a lightweight, stateless, **environment-agnostic** native Rust CLI (`tokio` + `hyper` + `quinn`/`h3` + `rustls`) that works identically on **bare-metal Linux, VMs, Docker / Compose, and Kubernetes** — with **zero Python, zero external `k6`, zero OpenSSL, and zero external runtime dependencies**. It helps teams answer three high-stakes performance questions with verifiable evidence instead of guesswork:

1. **Where are resources actually spent today?** (L0 read-only observability across app runtimes, databases, caches, queues, and gateways)
2. **Which layer breaks first under load — should we scale replicas or fix a bottleneck?** (L1–L3 native HTTP/1.1, HTTP/2, HTTP/3, gRPC, SSE & WebSocket load testing, auto-converging warmup, stepped ceiling discovery, stateless sharding, and 6-layer root-cause diagnosis)
3. **Did our change really improve performance — and does adding replicas scale linearly?** (6-dimension comparability-gated regression & `1 -> 2 -> N` scaling audits, turnkey CI gates, and built-in MCP server)

Every HTML report LoadCompass generates is a **single self-contained offline file** with **zero JavaScript, zero external assets, and strict CSP**. Output language automatically follows your OS/shell locale (Chinese or English, falling back to English), and can be overridden anytime via `--lang en|zh` or `LC_LANG=en|zh`.

---

## What Problems Does It Solve?

| Common Engineering Pain Point | How LoadCompass Solves It |
| --- | --- |
| **Guessing whether to scale instances** — Latency spikes, so teams blindly add replicas without knowing if CPU, CFS throttling, host nodes, GC/event-loop, DB/Redis/MQ, or downstream RPCs are the bottleneck. | **6-layer elimination audit** separates generator limits, network/TLS, payload transfer, container/host resources, multi-language runtimes (JVM / Go / Node.js / Python / Rust / .NET), DB/Cache/MQ/Gateway engines, distributed trace spans, and CPU profiles — spotlighting the real bottleneck at a glance. |
| **"HTTP 200 / 202" false positives** — Load tools report 100% HTTP success while business assertions fail, the load generator silently caps concurrency, or async workers die behind a fast `202 Accepted`. | **4-layer traffic accounting** (planned vs. arrived vs. HTTP vs. business success) + **submit vs. terminal completion tracking** + **async queue starvation detection** + automatic distortion counterexamples (`CONCURRENCY_CAPPED`, `HTTP_OK_BUSINESS_FAILED`, `SUBMIT_OK_TERMINAL_FAILED`). |
| **Uncomparable "before vs. after" & multi-replica tests** — Comparing runs with different replica counts, data volumes, sampling steps, or mocked vs. real dependencies produces misleading claims. | **6-dimension comparability gate** (`lc compare`) checks scenario/load, revision, quota/replicas, data scale, sampling, dependencies, and topology — plus **`--mode scaling`** to expose sub-linear `1 -> 2 -> N` scaling and multi-replica contention. |
| **Fear of load-testing write & multi-service flows** — Teams avoid testing writes or async pipelines for fear of polluting shared databases, leaking secrets, or leaving orphan tasks. | **Strict staged guardrails**: `LC_*` runtime env headers (never written to disk), loopback-first execution, explicit non-prod remote gate, pre-flight misrouting & late-callback rejection probes, graceful drain, cleanup, and zero-residue verification. |

---

## Capabilities (L0 → L3)

| Level / Mode | Focus | Key Capabilities |
| --- | --- | --- |
| **L0 · Observe** | Multi-stack resource baselines | Offline demo & export analysis (`demo`, `observe`); read-only Prometheus & optional Kubernetes collection (`collect`) covering container/host resources, MySQL/PostgreSQL, Redis, Kafka/RabbitMQ/RocketMQ, Elasticsearch/OpenSearch, MongoDB, Memcached, NGINX Ingress, Envoy, multi-language runtimes (JVM / Go / Node.js / Python / Rust / .NET), custom declarative `--signal-profile` JSON, and multi-standard HTTP traffic shares (OpenTelemetry / Micrometer / Prometheus). |
| **L1 · Read-Only Load** | Query capacity, ceiling & diagnosis | Zero-spec 30s probe (`quick`), offline plan review (`plan`), native Rust async engine (`run`) supporting **HTTP/1.1 Keep-Alive, HTTP/2 multiplexing, HTTP/3 (QUIC), zero-`protoc` gRPC unary, SSE streaming (with TTFT), and WebSocket (`ws://`/`wss://`)** over unified pure-Rust `rustls` (plus `--ca-cert` and auto-converging `--warmup`), smooth-weighted mixes, W3C `traceparent` capture, **stepped ceiling discovery with live host/Pod backpressure guards (`discover`)**, **stateless horizontal sharding & offline HDR merge (`run --shard i/N` + `merge`)**, Tempo/Jaeger/Zipkin span attribution (`traces`), Pyroscope/`pprof`/folded-stack CPU profiling (`profile`), 6-layer diagnosis (`diagnose`), zero-JS HTML reports (`report`), and regression + scaling audits (`compare --mode regression\|scaling`). |
| **L2 · Isolated Writes** | Writes, mixed loads & lifecycles | Explicit `level: "L2"` 6-domain isolation gate, concurrent mixed `workloads` (L1 reads + L2 writes), stateful sequential `phases` (`CREATE -> STOP -> DELETE` with `export_pool`/`from_pool`), pre-flight misrouting probe, async polling & queue fairness detection, `--max-terminal-failure-rate` stop guard, graceful drain, cleanup, and zero-residue verification. |
| **L3 · Full-Chain** | Multi-service flows & shadow routing | Explicit `level: "L3"` topology gate (`>= 2` real isolated services), `X-LoadCompass-Trace` correlation, late-callback rejection probe, progressive de-mocking & header-routed shadow traffic playbooks, hop bottleneck (`CHAIN_HOP_BOTTLENECK`), and cross-service timeout/backpressure retry-storm attribution (`CHAIN_RETRY_STORM`). |
| **CI & AI Agents** | Closed-loop automation | Built-in read-only/offline **stdio JSON-RPC 2.0 MCP server (`lc mcp`)**, turnkey GitHub Actions & GitLab CI regression gate templates (`examples/ci/`), and bundled Agent Skills (`skills/load-compass/`). |

---

## Quickstart & Usage

### 1. Install

Prebuilt archives for **Linux (`x86_64`, `arm64`)**, **macOS (`arm64`, `x86_64`)**, and **Windows (`x86_64`)**, plus official multi-arch container images (`ghcr.io/huahill/load-compass`) — zero runtime dependencies.

```sh
# Option A: download and extract from GitHub Releases
# macOS / Linux:
tar -xzf lc-<os>-<arch>.tar.gz
mv lc /usr/local/bin/lc
lc --help

# Windows (PowerShell):
Expand-Archive lc-windows-x86_64.zip -DestinationPath .\lc
.\lc\lc.exe --help

# Option B: install via cargo-binstall or build from source (Rust 1.80+)
cargo binstall load-compass
# or: cargo install --path .

# Option C: run via official multi-arch container image (linux/amd64 & linux/arm64)
docker run --rm ghcr.io/huahill/load-compass:latest --help
```

### 2. One-Line Quick Read-Only Probe (`lc quick`, Zero Config File)

Check any local (or authorized non-production) endpoint in one line with no `spec.json` and no `--out` directory required — `lc quick` enforces read-only `GET`/`HEAD`, built-in error/staleness stop guards, live terminal progress, and prints a structured summary card directly in the terminal:

```sh
# 1) Fastest 1-liner (defaults to 10 req/s × 10s, terminal-only card, zero files written)
lc quick http://127.0.0.1:8080/health

# 2) Tune rate / duration / auto-warmup / protocol (http1|http2|http3|sse|websocket) & assertions
lc quick http://127.0.0.1:8080/api/items?page=1 -r 20 -d 10 --warmup \
  --expect-json-path '$.items' --expect-json-type array
```

```text
LoadCompass Quick · PASS  [HTTP/1.1]
────────────────────────────────────────────────────────────────
  Target      GET http://127.0.0.1:8080/health
  Throughput  100 reqs in 10.0s (10.0 req/s · peak 1 VUs)
  Result      Biz OK 100.0% (100/100) · HTTP Error 0.00% (0)
  Latency     P50 1.8ms · P95 4.2ms · P99 5.1ms · Max 6.3ms
  Phases P95  connect 0.4ms · tls 0.0ms · wait(TTFB) 3.6ms · recv 0.2ms
────────────────────────────────────────────────────────────────
```

Need to probe an authorized non-production remote host or save artifacts for `lc diagnose` / `lc report`? Pass `--allow-remote-host <host>` and `-o <dir>`:

```sh
out=$(mktemp -d)
export LC_AUTH_TOKEN="Bearer <ephemeral-token>"

lc quick https://staging-api.example.internal/api/items \
  --allow-remote-host staging-api.example.internal \
  --environment staging \
  --header-from-env Authorization=LC_AUTH_TOKEN \
  -r 20 -d 15 -o "$out/quick"

lc diagnose --execution "$out/quick/execution.json" --out "$out/diag"
lc report --diagnosis "$out/diag/diagnosis.json" --metrics "$out/quick/metrics.json" --out "$out/report"
```

> Both positional `<URL>` and `--url <URL>` are supported. Pass `-p http1|http2|http3|sse|websocket`, `--warmup`, and optional `--ca-cert <PEM>` on `lc quick`, or `-q` / `--quiet` in CI scripts. Graduate to `lc plan` → `lc run` / `lc discover` when you need gRPC, `POST` SSE streaming, weighted mixes, sharding, or L2/L3 write verification.

### 3. Try Offline Demo & Synthetic Reports (Zero Network Access)

```sh
out=$(mktemp -d)
lc demo --out "$out/demo"
echo "Open in browser: $out/demo/report.html"
```

Run offline L1.4 diagnosis & L1.5 HTML report on the bundled synthetic dataset:

```sh
out=$(mktemp -d)
lc diagnose \
  --execution examples/l1.4-synthetic/execution.json \
  --service examples/l1.4-synthetic/service-summary.json \
  --dependencies examples/l1.4-synthetic/dependencies.json \
  --criteria examples/l1.4-synthetic/criteria.json \
  --out "$out/diag"

lc report \
  --diagnosis "$out/diag/diagnosis.json" \
  --metrics examples/l1.4-synthetic/metrics.json \
  --out "$out/report"
```

### 4. Stepped Ceiling Discovery, Stateless Sharding & Multi-Replica Audits

```sh
out=$(mktemp -d)

# Review a weighted HTTP/1.1, HTTP/2, HTTP/3, or gRPC spec offline
lc plan --spec examples/l1-weighted-mix.example.json --out "$out/plan"

# Stepped ceiling discovery with live Prometheus/host CPU backpressure guard (works via --telemetry-url or --kubeconfig)
lc discover --plan "$out/plan/plan.json" --scenario readonly-weighted-mix \
  --base-url http://127.0.0.1:8080 --rates 25,50,100,150 \
  --telemetry-url http://127.0.0.1:9090 --max-host-cpu-ratio 0.80 \
  --out "$out/discover"

# Stateless horizontal sharding across bare-metal/VM hosts, Docker Compose, or K8s Indexed Jobs + offline HDR merge
for i in 1 2 3; do
  lc run --plan "$out/plan/plan.json" --scenario readonly-weighted-mix \
    --base-url http://127.0.0.1:8080 --shard "${i}/3" --run-group "scale-1" \
    --out "$out/shard-${i}" &
done
wait
lc merge --input "$out/shard-1" --input "$out/shard-2" --input "$out/shard-3" --out "$out/merged"

# Regression comparison or 1 -> 2 -> N multi-replica scaling linearity audit
lc compare --mode scaling \
  --baseline "$out/diag-1rep/diagnosis.json" \
  --candidate "$out/diag-2rep/diagnosis.json" \
  --out "$out/scaling"
```

### 5. L2 Isolated Writes, L3 Shadow-Routing & Turnkey CI Gates

- **L2 / L3 plans & progressive de-mocking**: review [examples/l2-write-plan.example.json](examples/l2-write-plan.example.json), [examples/l3-chain-plan.example.json](examples/l3-chain-plan.example.json), the progressive de-mocking & shadow-routing kit ([examples/l3-progressive-democking/README.md](examples/l3-progressive-democking/README.md)), or the Kubernetes L2 sandbox kit ([examples/k8s-l2-sandbox/README.md](examples/k8s-l2-sandbox/README.md)).
- **Turnkey CI/CD regression gates**: drop [examples/ci/github-actions-regression.yml](examples/ci/github-actions-regression.yml) or [examples/ci/gitlab-ci-regression.yml](examples/ci/gitlab-ci-regression.yml) into your repo to comment `comparison.md` on PRs/MRs and fail non-zero (`exit 3`) on regressions.

See the [Complete Usage Guide](docs/en/guide.md) for all subcommands (`collect`, `traces`, `profile`, `merge`, `mcp`), custom `--signal-profile` JSON, and exit codes.

---

## AI & Agent Integration (MCP Server & Agent Skills)

LoadCompass is **agent-native** out of the box:

- **Built-in Stdio MCP Server (`lc mcp`)**: exposes strictly offline/read-only analysis tools (`lc_demo`, `lc_observe`, `lc_plan`, `lc_diagnose`, `lc_report`, `lc_compare`, `lc_profile`) over JSON-RPC 2.0 stdio without ever exposing remote load generation (`run`/`discover`) or cluster mutations:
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
- **Bundled Agent Skills**: [skills/load-compass/SKILL.md](skills/load-compass/SKILL.md) and short trigger [skills/lc/SKILL.md](skills/lc/SKILL.md) for **Claude Code**, **Codex**, **Antigravity**, **Cursor**, and other Agent Skills clients:
  ```sh
  npx skills add huahill/load-compass
  ```

---

## Compatibility

| Capability | Required | Optional |
| --- | --- | --- |
| `demo`, `observe`, `plan`, `quick`, `run`, `merge`, `discover`, `diagnose`, `report`, `compare`, `mcp` | Standalone `lc` binary (Linux / macOS / Windows) | None (works on bare-metal, VMs, Docker, or Kubernetes) |
| `collect`, `traces`, `profile` (live read-only Prometheus / Tempo / Jaeger / Zipkin / Pyroscope) | Standalone `lc` binary + direct `--backend-url` / `--telemetry-url` or trusted `--kubeconfig` | `kubectl` (only when querying via Kubernetes API service proxy) |

---

## Documentation

- [User Guide](docs/en/guide.md)
- [Architecture, Stage Boundaries & Non-Goals](docs/en/architecture.md)
- [CHANGELOG.md](CHANGELOG.md) · [SECURITY.md](SECURITY.md) · [CONTRIBUTING.md](CONTRIBUTING.md)

## License

Licensed under the [Apache License 2.0](LICENSE).
