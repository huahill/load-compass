# 渐进式去 Mock 与影子流量 L3 全链路实践套件

[English](README.md) | **简体中文**

本合成示例套件演示如何从“单服务 L2 + 全 Mock”平滑演进到多服务真实协同的 **L3 全链路压测**，在确保零生产数据污染的同时，精准定位跨服务超时、重试风暴与背压传导。

整套方案完全**环境无关**：同一份 Header 染色契约与 LoadCompass 命令可直接用于 **裸机 / 虚拟机**、**Docker Compose** 与 **Kubernetes**。

---

## 一、三阶段渐进式去 Mock 演进路径

| 阶段 | 真实隔离服务范围 | 仍保留 Mock 的边界 | 核心验证目标 |
| --- | --- | --- | --- |
| **阶段 A · L2 单服务隔离** | 仅入口服务（`checkout-gateway`） | 所有下游 RPC 与外部回调均走 WireMock | 先彻底清除入口服务自身的慢 SQL、索引、锁与连接池问题 |
| **阶段 B · L3 核心实链** | 入口 + 核心下游 + 异步消费者（`checkout-gateway` -> `inventory-service` -> `fulfillment-worker`） | 外部第三方支付网关（`payment-psp`） | 暴露跨服务超时设置错配、序列化开销、队列积压与重试风暴 |
| **阶段 C · L3 影子流量全链路** | 所有内部服务按 `X-LoadCompass-Shadow: true` 路由至独立影子库 Schema 与影子 MQ Topic | 仅保留收费/不可逆第三方接口（在 `chain.environment_diffs` 强制披露） | 逼近生产多跳拓扑核定真实容量边界，且零数据污染 |

---

## 二、染色头与影子路由隔离契约

全链路每一跳透传以下 3 个标准 Header：

| 请求头 | 作用 | 安全门禁规则 |
| --- | --- | --- |
| `X-LoadCompass-Run` | 压测批次隔离标记（`<run_id>`） | 任何写接口缺失该头**必须**返回 `400` / `403`（发压前由 `misrouting_probe` 自动核验） |
| `X-LoadCompass-Shadow` | 将数据库连接池、MQ Topic、Redis Key 前缀切换至独立影子资源（`true`） | 影子路由器在识别到 `X-LoadCompass-Shadow: true` 时禁止静默回落到主库/主队列 |
| `X-LoadCompass-Trace` | 全链路关联 ID（`<run_id>-<iter>`） | 无标记或未知 trace 的晚到回调**必须**返回 `4xx`（发压前由 `late_callback_probe` 核验） |

### 多部署形态落地方式（同一份计划、任意运行时）

- **Kubernetes**：为每个真实隔离服务挂载 [examples/k8s-l2-sandbox/02-misrouting-guard.yaml](../k8s-l2-sandbox/02-misrouting-guard.yaml) 零代码防误路由 Sidecar，或在 Ingress / Envoy / Istio 按 `X-LoadCompass-Shadow: true` 将流量分流到独立影子 Service 与影子库/队列。
- **Docker Compose**：在独立 Compose 网络中拉起 `checkout-gateway`、`inventory-service`、`fulfillment-worker` 与 `wiremock`，连接临时影子 MySQL/PostgreSQL/Kafka 容器，直接对 `http://127.0.0.1:<port>` 发压。
- **裸机 / 虚拟机**：在影子服务实例前部署 NGINX 或 Envoy 反向代理，拒绝无标记写入（`403`），并将 `X-LoadCompass-Run`、`X-LoadCompass-Shadow` 与 `X-LoadCompass-Trace` 透传至全部下游跳。

---

## 三、使用自带合成夹具完成离线演练

1. **离线审查 L3 影子路由计划（输出 `status: ready`）**：

```sh
OUT=$(mktemp -d)
lc plan \
  --spec examples/l3-progressive-democking/l3-shadow-routing.example.json \
  --out "$OUT/plan"
```

2. **离线诊断跨服务重试风暴与背压传导夹具**：

```sh
lc diagnose --lang zh \
  --execution examples/l3-progressive-democking/retry-storm-synthetic/execution.json \
  --service examples/l3-progressive-democking/retry-storm-synthetic/service-summary.json \
  --out "$OUT/diag"

lc report --lang zh \
  --diagnosis "$OUT/diag/diagnosis.json" \
  --metrics examples/l3-progressive-democking/retry-storm-synthetic/metrics.json \
  --out "$OUT/report"
```

预期诊断输出要点：
- `CHAIN_HOP_BOTTLENECK`：精确定位 `inventory-service` 为端到端耗时占比最高的主瓶颈跳。
- `CHAIN_RETRY_AMPLIFICATION` 与 `CHAIN_RETRY_STORM`：识别出 10 条链路累计 14 次重试叠加下游 `timeout` 与 `503`/`429` 背压拒绝，给出重试预算上限、指数退避抖动、上下游超时对齐及熔断限流建议。
- `CHAIN_MOCK_BOUNDARY`：强制披露 `payment-psp` 仍为 Mock 及 `inventory-service` 副本数差异，防止错误外推生产容量。
