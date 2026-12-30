# Progressive De-Mocking & Shadow-Traffic L3 Playbook

**English** | [简体中文](README.zh-CN.md)

This synthetic kit demonstrates how to graduate safely from single-service L2 tests (where downstream services are mocked) to real multi-service **L3** chains without leaking load traffic into production data stores or misattributing cross-service retry storms.

It is **environment-agnostic**: the exact same header-routing contract and LoadCompass commands work on **bare-metal / VM hosts**, **Docker Compose**, and **Kubernetes**.

---

## 1. Three-Stage Progressive De-Mocking Path

| Stage | Real Isolated Services | Remaining Mocks | Primary Goal |
| --- | --- | --- | --- |
| **Stage A · L2 Single Service** | Entry service only (`checkout-gateway`) | All downstream RPCs & external callbacks behind WireMock | Eliminate entry-service SQL/index/lock/pool bottlenecks first |
| **Stage B · L3 Core Chain** | Entry + core downstream + async worker (`checkout-gateway` -> `inventory-service` -> `fulfillment-worker`) | External third-party PSP (`payment-psp`) | Expose real inter-service timeouts, serialization overhead, queue lag, and retry storms |
| **Stage C · L3 Shadow-Routed Full Chain** | All internal services sharing an isolated shadow DB schema / shadow MQ topic routed by `X-LoadCompass-Shadow: true` | Only paid/irreversible third-party gateways (always disclosed in `chain.environment_diffs`) | Verify production-like multi-hop capacity boundaries with zero contamination |

---

## 2. Header-Routed Shadow Isolation Contract

Every hop in the chain propagates three standardized headers:

| Header | Purpose | Safety Rule |
| --- | --- | --- |
| `X-LoadCompass-Run` | Batch isolation marker (`<run_id>`) | Missing marker on any write endpoint **must** return `400` or `403` (verified by `misrouting_probe` before load starts) |
| `X-LoadCompass-Shadow` | Routes DB connection pool / MQ topic / Redis key prefix to isolated shadow resources (`true`) | Shadow write router refuses fallback to primary storage when `X-LoadCompass-Shadow: true` is present |
| `X-LoadCompass-Trace` | End-to-end correlation ID (`<run_id>-<iter>`) | Late or unknown callbacks without a valid trace **must** return `4xx` (verified by `late_callback_probe`) |

### Deployment Topologies (Same Plan, Any Runtime)

- **Kubernetes**: attach the zero-code misrouting guard from [examples/k8s-l2-sandbox/02-misrouting-guard.yaml](../k8s-l2-sandbox/02-misrouting-guard.yaml) to each real isolated Deployment, or route `X-LoadCompass-Shadow: true` at Ingress / Envoy / Istio to dedicated shadow Services backed by isolated DB schemas and MQ topics.
- **Docker Compose**: run `checkout-gateway`, `inventory-service`, `fulfillment-worker`, and `wiremock` on an isolated Compose network pointing to ephemeral shadow MySQL/PostgreSQL/Kafka containers, and drive load against `http://127.0.0.1:<port>`.
- **Bare-Metal / VM Hosts**: place an NGINX or Envoy reverse proxy in front of shadow service instances that rejects unmarked writes (`403`) and forwards `X-LoadCompass-Run`, `X-LoadCompass-Shadow`, and `X-LoadCompass-Trace` across hops.

---

## 3. Offline Verification With Included Synthetic Fixtures

1. **Validate the L3 shadow-routing plan (`status: ready`)**:

```sh
OUT=$(mktemp -d)
lc plan \
  --spec examples/l3-progressive-democking/l3-shadow-routing.example.json \
  --out "$OUT/plan"
```

2. **Diagnose the synthetic cross-service retry-storm & backpressure fixture**:

```sh
lc diagnose \
  --execution examples/l3-progressive-democking/retry-storm-synthetic/execution.json \
  --service examples/l3-progressive-democking/retry-storm-synthetic/service-summary.json \
  --out "$OUT/diag"

lc report \
  --diagnosis "$OUT/diag/diagnosis.json" \
  --metrics examples/l3-progressive-democking/retry-storm-synthetic/metrics.json \
  --out "$OUT/report"
```

Expected diagnosis highlights:
- `CHAIN_HOP_BOTTLENECK`: pinpoints `inventory-service` as the dominant E2E latency hop.
- `CHAIN_RETRY_AMPLIFICATION` & `CHAIN_RETRY_STORM`: surfaces `14` retries across `10` traces paired with downstream `timeout` and `503`/`429` backpressure rejections, advising bounded retry budgets, jittered backoff, aligned deadlines, and circuit breaking.
- `CHAIN_MOCK_BOUNDARY`: explicitly discloses that `payment-psp` remains mocked and `inventory-service` runs fewer replicas than production.
