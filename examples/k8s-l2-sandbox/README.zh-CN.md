# LoadCompass · K8s L2 隔离压测沙箱开箱即用套件

[English](README.md) | **简体中文**

本目录提供一套**与业务无关、可跨项目复用的 Kubernetes L2 隔离压测清单套件**，适用于任何语言（Java / Go / Node.js / Python / Rust）的微服务：直接复用正式构建镜像，**无需向生产代码侵入压测逻辑**，也不污染日常测试或生产环境。

> **安全边界**：仅限部署在**获明确授权的非生产集群**，并指向**独立隔离数据库 Schema**；严禁指向生产或共享业务库。

---

## 标准拓扑（全团队复用）

```text
LoadCompass (`lc run`)
    │  Authorization（LC_* 环境变量）+ X-LoadCompass-Run + Idempotency-Key
    ▼
[misrouting-guard Sidecar :8088]  （02-misrouting-guard.yaml · 官方 nginx 镜像）
    ├── 写请求缺 X-LoadCompass-Run ──▶ 直接返回 HTTP 403（自动通过 misrouting_probe）
    ├── /internal/loadtest/runs/* ──▶ [cleanup-harness Sidecar :18090]（04-cleanup-harness.example.yaml）
    └── 其余业务流量 ───────────────▶ [业务正式镜像容器 :8080]（03-target-deployment.example.yaml）
                                         ├── 独立隔离数据库 Schema（K8s Secret 注入）
                                         ├── Prometheus ServiceMonitor + OTLP 链路追踪（Tempo/Jaeger）
                                         └── 集群共享 WireMock（01-wiremock.yaml · 拟真延迟 + 异步状态机桩）
```

---

## 清单文件一览

| 文件 | 部署频率 | 用途 |
| --- | --- | --- |
| [00-namespace.yaml](00-namespace.yaml) | 每集群一次 | 创建带隔离标签的独立 `loadtest` 命名空间。 |
| [01-wiremock.yaml](01-wiremock.yaml) | 每集群一次 | 集群共享 WireMock 外部依赖桩，内置拟真延迟同步桩与有状态异步轮询桩示例。 |
| [02-misrouting-guard.yaml](02-misrouting-guard.yaml) | 每集群一次 | 零代码通用 Nginx 防误路由网关 ConfigMap：拦截无标记写请求（`403`）并分流清理端点。 |
| [04-cleanup-harness.example.yaml](04-cleanup-harness.example.yaml) | 按服务定制 | 配置驱动的清理与零残留核验 Sidecar（暴露 `DELETE /internal/loadtest/runs/{runId}` 与 `GET .../count`）。 |
| [03-target-deployment.example.yaml](03-target-deployment.example.yaml) | 按服务定制 | 复用真实业务镜像的 Deployment + Service + ServiceMonitor 模板（隔离库、WireMock、关闭定时任务、接入监控与链路）。 |

---

## 换一个新项目只需 3 步

### 第 1 步：在非生产集群一次性部署共享底座

```sh
kubectl --kubeconfig "$NONPROD_KUBECONFIG" apply -f 00-namespace.yaml
kubectl --kubeconfig "$NONPROD_KUBECONFIG" apply -f 01-wiremock.yaml
kubectl --kubeconfig "$NONPROD_KUBECONFIG" apply -f 02-misrouting-guard.yaml
```

### 第 2 步：拉起目标服务的隔离压测实例

1. 在测试 MySQL 中新建独立库（如 `catalog_loadtest`），在 `loadtest` 命名空间创建对应 Secret：
   ```sh
   kubectl --kubeconfig "$NONPROD_KUBECONFIG" -n loadtest create secret generic catalog-loadtest-db \
     --from-literal=url='jdbc:mysql://nonprod-mysql.internal:3306/catalog_loadtest' \
     --from-literal=username='loadtest_user' \
     --from-literal=password='<isolated-nonprod-password>'
   ```
2. 将 `03-target-deployment.example.yaml` 与 `04-cleanup-harness.example.yaml` 拷贝到外部目录，替换镜像名与清理配置，并在 `wiremock-mappings` 中追加该服务外部依赖的桩 JSON 后部署：
   ```sh
   kubectl --kubeconfig "$NONPROD_KUBECONFIG" apply -f /path/to/your-cleanup-harness.yaml
   kubectl --kubeconfig "$NONPROD_KUBECONFIG" apply -f /path/to/your-target-deployment.yaml
   ```
   后续通过公司常规 CI/CD 构建出新镜像后，只需一条命令切换沙箱镜像，无需修改共享测试环境配置：
   ```sh
   kubectl --kubeconfig "$NONPROD_KUBECONFIG" -n loadtest set image deployment/catalog-loadtest app=<新版本镜像>
   ```

### 第 3 步：运行 LoadCompass 集群级 L2 全闭环

参考 [examples/l2-write-plan.example.json](../l2-write-plan.example.json) 与 [完整使用指南](../../docs/zh-CN/guide.md#4-l2--隔离写入与异步任务验证)：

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

压测结束后一键缩容至 0 副本，不占集群闲置资源：

```sh
kubectl --kubeconfig "$NONPROD_KUBECONFIG" -n loadtest scale deployment/catalog-loadtest --replicas=0
```
