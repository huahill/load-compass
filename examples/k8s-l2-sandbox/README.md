# LoadCompass · Drop-In Kubernetes L2 Sandbox Kit

**English** | [简体中文](README.zh-CN.md)

This directory provides a **project-agnostic, drop-in Kubernetes manifest bundle** for running **L2 isolated write & async load tests** against **any microservice** (Java, Go, Node.js, Python, Rust) without adding load-test code to your production image or touching shared staging/production environments.

> **Safety reminder**: Deploy ONLY in an explicitly authorized **non-production** cluster and point ONLY to an **isolated database schema**. Never apply these manifests to production or shared databases.

---

## Architecture (Reusable Across All Microservices)

```text
LoadCompass (`lc run`)
    │  Authorization (LC_* env) + X-LoadCompass-Run + Idempotency-Key
    ▼
[misrouting-guard sidecar :8088]  (02-misrouting-guard.yaml · official nginx image)
    ├── Write request without X-LoadCompass-Run ──▶ HTTP 403 (passes `misrouting_probe`)
    ├── /internal/loadtest/runs/* ──▶ [cleanup-harness sidecar :18090] (04-cleanup-harness.example.yaml)
    └── Business traffic ───────────▶ [your real app image :8080] (03-target-deployment.example.yaml)
                                         ├── Isolated DB schema (K8s Secret)
                                         ├── Prometheus ServiceMonitor + OTLP Tracing (Tempo/Jaeger)
                                         └── Shared WireMock (01-wiremock.yaml · realistic latency + async stubs)
```

---

## Files Included

| File | Scope | Purpose |
| --- | --- | --- |
| [00-namespace.yaml](00-namespace.yaml) | Once per cluster | Creates the isolated `loadtest` namespace with isolation labels. |
| [01-wiremock.yaml](01-wiremock.yaml) | Once per cluster | Shared WireMock deployment with realistic-latency sync & stateful async polling stub examples. |
| [02-misrouting-guard.yaml](02-misrouting-guard.yaml) | Once per cluster | Zero-code Nginx reverse proxy ConfigMap that blocks unmarked write requests (`403`) and routes `/internal/loadtest/*`. |
| [04-cleanup-harness.example.yaml](04-cleanup-harness.example.yaml) | Per service | Config-driven cleanup & zero-residue sidecar (`DELETE /internal/loadtest/runs/{runId}` & `GET .../count`). |
| [03-target-deployment.example.yaml](03-target-deployment.example.yaml) | Per service | Deployment + Service + ServiceMonitor reusing your real app image with isolated DB, WireMock URL, and disabled schedulers. |

---

## 3-Step Onboarding for Any New Service

### 1. Deploy Shared Base Once in a Non-Prod Cluster

```sh
kubectl --kubeconfig "$NONPROD_KUBECONFIG" apply -f 00-namespace.yaml
kubectl --kubeconfig "$NONPROD_KUBECONFIG" apply -f 01-wiremock.yaml
kubectl --kubeconfig "$NONPROD_KUBECONFIG" apply -f 02-misrouting-guard.yaml
```

### 2. Instantiate Your Service's Isolated Sandbox

1. Create an isolated DB schema (e.g. `my_service_loadtest`) and store its credentials in a Secret inside `loadtest`:
   ```sh
   kubectl --kubeconfig "$NONPROD_KUBECONFIG" -n loadtest create secret generic catalog-loadtest-db \
     --from-literal=url='jdbc:mysql://nonprod-mysql.internal:3306/catalog_loadtest' \
     --from-literal=username='loadtest_user' \
     --from-literal=password='<isolated-nonprod-password>'
   ```
2. Copy `03-target-deployment.example.yaml` and `04-cleanup-harness.example.yaml` outside this repo, replace the image tag (`registry.example.test/...`) and cleanup config, add your service's external mock JSONs to `wiremock-mappings`, and apply:
   ```sh
   kubectl --kubeconfig "$NONPROD_KUBECONFIG" apply -f /path/to/your-cleanup-harness.yaml
   kubectl --kubeconfig "$NONPROD_KUBECONFIG" apply -f /path/to/your-target-deployment.yaml
   ```
   On future releases built by your normal CI/CD pipeline, upgrade the sandbox in one command without touching shared staging Nacos/ConfigMaps:
   ```sh
   kubectl --kubeconfig "$NONPROD_KUBECONFIG" -n loadtest set image deployment/catalog-loadtest app=<new-release-image>
   ```

### 3. Run the Full L2 Closed Loop with `lc`

Follow [examples/l2-write-plan.example.json](../l2-write-plan.example.json) and the [Usage Guide](../../docs/en/guide.md#4-l2--isolated-write--async-task-verification):

```sh
OUT=$(mktemp -d)
export LC_AUTH_TOKEN="Bearer <isolated-nonprod-token>"
HOST="catalog-loadtest.nonprod.example.test"

lc plan --spec "$OUT/l2-spec.json" --out "$OUT/plan"
lc run --plan "$OUT/plan/plan.json" --scenario async-job-lifecycle \
  --base-url "https://${HOST}" --allow-remote-host "$HOST" \
  --max-error-rate 0.05 --max-terminal-failure-rate 0.05 --max-stale-seconds 15 \
  --out "$OUT/run"

lc collect --kubeconfig "$NONPROD_KUBECONFIG" --environment isolated-lab \
  --namespace loadtest --deployment catalog-loadtest --container app \
  --prom-namespace monitoring --minutes 5 --step-seconds 10 --out "$OUT/l0"

lc traces --execution "$OUT/run/execution.json" --kubeconfig "$NONPROD_KUBECONFIG" \
  --trace-namespace monitoring --trace-service tempo --out "$OUT/traces"

lc diagnose --execution "$OUT/run/execution.json" --service "$OUT/l0/summary.json" \
  --traces "$OUT/traces/traces.json" --out "$OUT/diag"
lc report --diagnosis "$OUT/diag/diagnosis.json" --metrics "$OUT/run/metrics.json" --out "$OUT/report"
```

When finished, scale the sandbox down to zero replicas so it consumes no idle cluster resources:

```sh
kubectl --kubeconfig "$NONPROD_KUBECONFIG" -n loadtest scale deployment/catalog-loadtest --replicas=0
```
