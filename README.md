# LoadCompass

**English** | [简体中文](README.zh-CN.md)

[![Changelog](https://img.shields.io/badge/Keep_a_Changelog-2.0.0-E05735)](CHANGELOG.md)
[![Rust 1.80+](https://img.shields.io/badge/rust-1.80%2B-orange.svg)](#compatibility)
[![Single Native Binary](https://img.shields.io/badge/runtime%20deps-0%20(native%20engine)-brightgreen.svg)](#compatibility)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

> **Evidence-driven performance baselines, bottleneck isolation, and staged capacity verification for Kubernetes services — in a single standalone native Rust binary with a built-in async load engine.**

---

## What Is LoadCompass?

LoadCompass (`lc` / `loadcompass`) is a lightweight, stateless native Rust CLI (`tokio` + `hyper` + `native-tls`) that helps engineering teams answer three high-stakes performance questions using verifiable data instead of guesswork — with **zero Python, zero external `k6`, and zero external runtime dependencies**:

1. **Where are resources actually spent today?** (L0 read-only observability baselines)
2. **Which layer breaks first under load — should we scale Pods or fix a bottleneck?** (L1–L3 staged native load testing & layered root-cause diagnosis)
3. **Did our optimization really make the service faster under comparable conditions?** (L1.5 comparability-gated regression comparison)

Every HTML report LoadCompass generates is a **single self-contained offline file** with **zero JavaScript, zero external assets, and strict CSP**. Output language automatically follows your OS/shell locale (Chinese or English, falling back to English), and can be overridden anytime via `--lang en|zh` or `LC_LANG=en|zh`.

---

## What Problems Does It Solve?

| Common Engineering Pain Point | How LoadCompass Solves It |
| --- | --- |
| **Guessing whether to scale Pods** — Latency spikes, so teams blindly add replicas without knowing if CPU, CFS throttling, host nodes, GC, DB pools, or downstream RPCs are the bottleneck. | **6-layer elimination audit** separates generator limits, network/TLS, payload transfer, Pod CPU/memory/CFS throttling, host node saturation, and app runtime/downstream I/O, spotlighting the real bottleneck in one glance. |
| **"HTTP 200 / 202" false positives** — Load tools report 100% HTTP success while business assertions fail, the load generator silently caps concurrency, or async workers die behind a fast `202 Accepted`. | **4-layer traffic accounting** (planned vs. arrived vs. HTTP vs. business success) + **submit vs. terminal completion tracking** + automatic distortion counterexamples (`CONCURRENCY_CAPPED`, `HTTP_OK_BUSINESS_FAILED`, `SUBMIT_OK_TERMINAL_FAILED`). |
| **Uncomparable "before vs. after" tests** — Comparing runs with different replica counts, data volumes, sampling steps, or mocked vs. real dependencies produces misleading regression claims. | **6-dimension comparability gate** checks scenario/load, revision, quota/replicas, data scale, sampling, dependencies, and chain topology — refusing regression verdicts whenever conditions are incomparable. |
| **Fear of load-testing write & multi-service flows** — Teams avoid testing writes or async pipelines for fear of polluting shared databases, leaking secrets, or leaving orphan tasks. | **Strict staged guardrails**: `LC_*` runtime env headers (never written to disk), loopback-first execution, explicit non-prod remote gate, pre-flight misrouting & late-callback rejection probes, graceful drain, cleanup, and zero-residue verification. |

---

## Capabilities (L0 → L3)

| Level | Focus | Key Capabilities |
| --- | --- | --- |
| **L0 · Observe** | Resource baselines | Offline demo & export analysis (`demo`, `observe`); read-only K8s snapshots & Prometheus range collection (`collect`) with historical limits, CFS throttling, Pod packet drops, anonymized host CPU, JVM/HikariCP signals, and **multi-standard HTTP traffic shares** (OpenTelemetry / Micrometer / generic Prometheus). |
| **L1 · Read-Only Load** | Query capacity & diagnosis | Offline plan safety review (`plan`), runtime `LC_*` auth headers (zero secrets on disk), deterministic smooth-weighted multi-endpoint mixes, built-in native Rust async load engine (`run`) with HTTP/1.1 Keep-Alive connection pooling (`--no-keepalive`), automatic W3C `traceparent` injection & slow `trace_id` capture (`--no-trace-w3c`), sanitized experiment parameter snapshots (`--param KEY=VALUE`), microsecond HTTP phase timing & real-time auto-stop, read-only distributed trace collection from Tempo / Jaeger / Zipkin (`traces`), 6-layer + internal Span bottleneck diagnosis + 5-lever framework-agnostic tuning recommendations (`diagnose --traces`), zero-JS HTML reports (`report`), and 6-dimension regression comparison with parameter change diffs (`compare`). |
| **L2 · Isolated Writes** | Writes & async jobs | Explicit `level: "L2"` 6-domain isolation gate (`credentials`, `database`, `cache`, `queue`, `scheduler`, `external_calls`), declarative JSON body templates & response extraction, async polling & cancel, pre-flight misrouting probe, `--max-terminal-failure-rate` stop guard, graceful drain, cleanup, and zero-residue verification. |
| **L3 · Full-Chain** | Multi-service flows | Explicit `level: "L3"` topology gate (`>= 2` real isolated services, blocking shared/unknown), per-iteration `X-LoadCompass-Trace` correlation, pre-flight late-callback rejection probe, post-drain hop trace collection, end-to-end multi-hop bottleneck attribution (`CHAIN_HOP_BOTTLENECK`), and explicit mock/environment-diff disclosure. |

---

## Quickstart & Usage

### 1. Install

Standalone native binaries for **Linux (`x86_64`, `arm64`)**, **macOS (`arm64`, `x86_64`)**, and **Windows (`x86_64`)**, plus official multi-arch container images (`ghcr.io/huahill/load-compass`) — zero runtime dependencies.

```sh
# Option A: download the raw binary directly from GitHub Releases
# macOS / Linux:
chmod +x lc-<os>-<arch>
mv lc-<os>-<arch> /usr/local/bin/lc
lc --help

# Windows (PowerShell):
.\lc-windows-x86_64.exe --help

# Option B: install via cargo-binstall or build from source (Rust 1.80+)
cargo binstall load-compass
# or: cargo install --path .

# Option C: run via official multi-arch container image (linux/amd64 & linux/arm64)
docker run --rm ghcr.io/huahill/load-compass:latest --help
```

### 2. Quick Read-Only Probe in 30 Seconds (`lc quick`, Zero Config File)

Need a fast read-only check on a local or authorized non-production HTTP endpoint without writing a `spec.json` first? `lc quick` enforces read-only `GET`/`HEAD`, built-in error/staleness stop guards, live terminal progress, and writes standard `plan.json`, `execution.json`, and `metrics.json` artifacts:

```sh
out=$(mktemp -d)

# 1) Localhost probe (defaults to HTTP 200 + non-empty body assertion)
lc quick \
  --url http://127.0.0.1:8080/api/items?page=1 \
  --rate 20 \
  --duration 10 \
  --expect-json-path '$.items' \
  --expect-json-type array \
  --out "$out/quick"

# 2) Authorized non-production remote probe with runtime LC_* auth header (zero secrets on disk)
export LC_AUTH_TOKEN="Bearer <ephemeral-token>"
lc quick \
  --url https://staging-api.example.internal/api/items \
  --allow-remote-host staging-api.example.internal \
  --environment staging \
  --header-from-env Authorization=LC_AUTH_TOKEN \
  --expect-contains '"items"' \
  --rate 20 \
  --duration 15 \
  --out "$out/quick-remote"

# 3) Pipe straight into offline diagnosis & zero-JS HTML report
lc diagnose --execution "$out/quick/execution.json" --out "$out/diag"
lc report --diagnosis "$out/diag/diagnosis.json" --metrics "$out/quick/metrics.json" --out "$out/report"
```

> Pass `-q` / `--quiet` to suppress live `stderr` progress output in CI scripts. When you need weighted multi-endpoint mixes, stepped ceiling discovery (`lc discover`), or L2/L3 write verification, graduate to a reviewed `spec.json` via `lc plan` → `lc run`.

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

### 4. L0 · Live Read-Only Cluster Observation

Collect short-window Prometheus history + K8s backend diagnostics + read-only endpoint traffic shares (requires authorized kubeconfig & `kubectl`):

```sh
out=$(mktemp -d)
lc collect \
  --kubeconfig /path/to/nonprod.kubeconfig \
  --environment staging \
  --namespace app-ns \
  --deployment my-service \
  --container my-service \
  --prom-namespace monitoring \
  --minutes 30 \
  --step-seconds 15 \
  --out "$out/l0"
```

### 5. L1 · Guarded Read-Only Load, Diagnosis & Regression

Start directly from the multi-endpoint weighted template [examples/l1-weighted-mix.example.json](examples/l1-weighted-mix.example.json) (or single-endpoint [examples/l1.1-plan.example.json](examples/l1.1-plan.example.json)):

```sh
out=$(mktemp -d)

# 1) Offline safety review (zero network requests)
lc plan --spec examples/l1-weighted-mix.example.json --out "$out/plan"

# 2) Dry-run to validate execution config without sending traffic (runtime auth uses LC_* env vars only)
export LC_AUTH_TOKEN="Bearer your-nonprod-token"
lc run --plan "$out/plan/plan.json" --scenario readonly-weighted-mix \
  --base-url http://127.0.0.1:8080 --dry-run --out "$out/dry"

# 3) Guarded execution via built-in native Rust engine (remote non-prod requires --allow-remote-host + stop guards)
lc run --plan "$out/plan/plan.json" --scenario readonly-weighted-mix \
  --base-url https://staging.example.test \
  --allow-remote-host staging.example.test \
  --max-error-rate 0.05 --max-stale-seconds 10 --max-p95-latency-ms 1000 \
  --out "$out/run"

# 4) Optional: pull slow-request spans from Grafana Tempo / Jaeger / Zipkin (read-only via K8s proxy or --backend-url)
lc traces --execution "$out/run/execution.json" \
  --kubeconfig /path/to/nonprod.kubeconfig \
  --trace-namespace monitoring --trace-service tempo \
  --out "$out/traces"

# 5) Offline diagnosis & zero-JS HTML report (add --traces to pinpoint slow SQL / downstream RPCs & N+1 loops)
lc diagnose --execution "$out/run/execution.json" --service "$out/l0/summary.json" \
  --traces "$out/traces/traces.json" --out "$out/diag"
lc report --diagnosis "$out/diag/diagnosis.json" --metrics "$out/run/metrics.json" --out "$out/report"

# 6) Cross-run regression comparison (6-dimension comparability gate)
lc compare \
  --baseline "$out/baseline/diagnosis.json" \
  --candidate "$out/candidate/diagnosis.json" \
  --baseline-meta "$out/baseline-meta.json" \
  --candidate-meta "$out/candidate-meta.json" \
  --out "$out/compare"
```

### 6. L2 Isolated Writes & L3 Multi-Service Full-Chain

Review the bundled synthetic L2 and L3 specifications offline, or deploy the reusable Kubernetes sandbox kit ([examples/k8s-l2-sandbox/README.md](examples/k8s-l2-sandbox/README.md)) with shared WireMock, zero-code Nginx misrouting guard, and cleanup sidecar:

```sh
out=$(mktemp -d)
lc plan --spec examples/l2-write-plan.example.json --out "$out/plan-l2"
lc plan --spec examples/l3-chain-plan.example.json --out "$out/plan-l3"
```

See the [Complete Usage Guide](docs/en/guide.md) for full JSON schemas (`headers_from_env`, `selection: "weighted"`, L2 `isolation` & `poll`, L3 `chain` & `trace_query`) and exit codes.

---

## AI & Agent Integration (Agent Skills)

LoadCompass is designed to be **agent-native** — every command is stateless, writes structured JSON (`summary.json`, `plan.json`, `diagnosis.json`, `comparison.json`) alongside a zero-JS offline HTML report, uses deterministic exit codes (`0` pass, `2` invalid input, `3` blocked/breached/not comparable, `4` failed, `5` stopped by guard), and enforces hard safety guardrails so an AI agent cannot accidentally hit production or persist credentials.

This repository bundles ready-to-use **Agent Skills** ([skills/load-compass/SKILL.md](skills/load-compass/SKILL.md) and short trigger [skills/lc/SKILL.md](skills/lc/SKILL.md)) compatible with **Claude Code**, **Codex**, **Antigravity**, **Cursor**, and other Agent Skills clients:

```sh
# 1) Make sure `lc` is on PATH (download from Releases or `cargo install --path .`)
lc --version

# 2) Install the bundled skills via the Agent Skills CLI
npx skills add huahill/LoadCompass

# Or clone and symlink manually into your agent's skills directory (e.g. ~/.agents/skills or ~/.claude/skills)
git clone https://github.com/huahill/LoadCompass.git
ln -s "$PWD/LoadCompass/skills/load-compass" ~/.agents/skills/load-compass
ln -s "$PWD/LoadCompass/skills/lc" ~/.agents/skills/lc
```

Once installed, ask your AI agent directly:
- *"Use `$lc` to generate an offline demo baseline and walk me through the report."*
- *"Use `$lc` with kubeconfig `<path>` to collect a 30-minute read-only L0 baseline and endpoint traffic shares for `<deployment>` in `<namespace>`."*
- *"Use `$lc` to review this L1/L2 plan offline, run a guarded non-prod load test with stop thresholds, and diagnose which layer bottlenecks first."*

---

## Compatibility

| Capability | Required | Optional |
| --- | --- | --- |
| `demo`, `observe`, `plan`, `run`, `diagnose`, `report`, `compare` | Standalone `lc` binary (Linux / macOS / Windows) | None (native Rust async load engine built in) |
| `collect`, `traces` (live read-only K8s / Prometheus / Tempo / Jaeger / Zipkin) | Standalone `lc` binary & trusted kubeconfig (or `--backend-url`) | `kubectl` (for K8s API service proxy) |

---

## Documentation

- [User Guide](docs/en/guide.md)
- [Architecture & Key Decisions](docs/en/architecture.md)
- [Roadmap & Stage Boundaries](docs/en/roadmap.md)
- [CHANGELOG.md](CHANGELOG.md) · [SECURITY.md](SECURITY.md) · [CONTRIBUTING.md](CONTRIBUTING.md)

## License

Licensed under the [Apache License 2.0](LICENSE).
