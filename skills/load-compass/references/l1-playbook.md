# LoadCompass · L0 & L1 标准化操作手册

本手册给出**任意环境（裸机、虚拟机、Docker 或 Kubernetes）+ HTTP/HTTP2/HTTP3/gRPC/SSE/WebSocket 服务**可直接套用的 L0 基线观测与 L1 多接口混合阶梯压测标准流程（也可直接使用 `lc discover` 自动阶梯摸顶，或在单接口场景先用一行 `lc quick <URL>` 快速探测）。所有命令使用合成占位符，严禁在仓库中保存真实域名、kubeconfig、Token 或在线输出。

---

## 一、L0 标准只读基线（压测前必做）

在发任何流量前，先通过只读采集确认目标副本状态、容器限额、监控指标覆盖以及真实接口流量占比：

```sh
OUT=$(mktemp -d)

# 1. 短窗口历史基线 + 后端诊断 + 只读接口流量占比（推荐 30 分钟，15 秒步长）
lc collect \
  --kubeconfig "$NONPROD_KUBECONFIG" \
  --environment staging \
  --namespace app-ns \
  --deployment catalog \
  --container api \
  --prom-namespace monitoring \
  --minutes 30 \
  --step-seconds 15 \
  --out "$OUT/l0-30m"
```

进入 L1 前核对 4 项前置条件（对应 `$OUT/l0-30m/summary.json`）：
1. **副本与版本稳定**：`desired == ready == available`，压测期间无滚动发布。
2. **容器限额齐全**：目标容器已设置一致的 CPU / Memory `limits`，避免占比无法计算。
3. **监控能力就绪**：Prometheus 已采集 cAdvisor / kube-state-metrics；如需定位应用内部瓶颈，确认已采集 JVM/HikariCP 或应用 HTTP 指标。
4. **接口权重参考**：如 `summary.json` 输出了 `endpoint_shares`，优先按真实读接口占比配置 L1 混合权重；否则按业务经验给定（如列表 50 / 详情 25 / 附属查询 15 / 汇总 10）。

---

## 二、L1 多接口加权混合阶梯压测（T1 → T2 → T3）

### 1. 准备脱敏计划与 SLO 阈值

直接复制 [examples/l1-weighted-mix.example.json](../../../examples/l1-weighted-mix.example.json) 到工作区外的临时目录，替换 `target`、各只读步骤 `path`/`query`/`weight`/`assertions` 与每档负载参数：

| 档位建议 | 目标速率 (`iterations_per_second`) | 时长 (`duration_seconds`) | 并发上限 (`max_concurrency`) | 请求总上限 (`max_total_requests`) | 目标 |
| --- | ---: | ---: | ---: | ---: | --- |
| **T1 · 下界基线** | `10` | `60` | `20` | `1200` | 验证正常负载稳态达标 |
| **T2 · 中档阶梯** | `25` | `60` | `50` | `2500` | 探测拐点与首个瓶颈层 |
| **T3 · 高档阶梯** | `50` | `60` | `100` | `5000` | 仅在 T2 通过时执行 |

> 参数经验公式：`max_concurrency >= 目标速率 × SLO_P95(秒) × 2`（防止发压机并发提前触顶导致测量失真）；`max_total_requests >= 目标速率 × 时长 × 1.5`。

准备 SLO 标准文件 `$OUT/criteria.json`：

```json
{
  "schema": 1,
  "max_p95_latency_ms": 1000.0
}
```

### 2. 单档标准六步流水线（T1 演示，T2/T3 同理）

```sh
# 凭据只走 LC_* 环境变量，绝不落盘
export LC_AUTH_TOKEN="Bearer <your-nonprod-token>"

TIER="t1"
HOST="staging.example.test"

# Step 1: 离线安全审查（确认 status == ready，blocked 严禁执行）
lc plan --spec "$OUT/${TIER}-spec.json" --out "$OUT/$TIER/plan"

# Step 2: 零流量演练校验
lc run --plan "$OUT/$TIER/plan/plan.json" --scenario readonly-weighted-mix \
  --base-url "https://${HOST}" --dry-run --out "$OUT/$TIER/dry"

# Step 3: 受控发压（自动开启 Keep-Alive + W3C traceparent + 实时停测守卫）
lc run --plan "$OUT/$TIER/plan/plan.json" --scenario readonly-weighted-mix \
  --base-url "https://${HOST}" \
  --allow-remote-host "$HOST" \
  --max-error-rate 0.05 \
  --max-stale-seconds 10 \
  --max-p95-latency-ms 1500 \
  --out "$OUT/$TIER/run"
RUN_EXIT=$?

# Step 4: 立即采集对齐主窗的 L0 短窗口时序（含 CFS/JVM/HikariCP/宿主机）
lc collect \
  --kubeconfig "$NONPROD_KUBECONFIG" \
  --environment staging \
  --namespace app-ns \
  --deployment catalog \
  --container api \
  --prom-namespace monitoring \
  --minutes 5 \
  --step-seconds 10 \
  --out "$OUT/$TIER/l0"

# Step 5（可选）: 若集群部署了 Tempo / Jaeger / Zipkin，只读拉取慢请求链路
TRACE_ARGS=""
if lc traces --execution "$OUT/$TIER/run/execution.json" \
  --kubeconfig "$NONPROD_KUBECONFIG" \
  --trace-namespace monitoring --trace-service tempo \
  --out "$OUT/$TIER/traces"; then
  TRACE_ARGS="--traces $OUT/$TIER/traces/traces.json"
fi

# Step 6: 纯离线六层诊断 + 分接口 Span 零 JS HTML 报告
lc diagnose \
  --execution "$OUT/$TIER/run/execution.json" \
  --service "$OUT/$TIER/l0/summary.json" \
  --criteria "$OUT/criteria.json" \
  $TRACE_ARGS \
  --out "$OUT/$TIER/diag"

lc report \
  --diagnosis "$OUT/$TIER/diag/diagnosis.json" \
  --metrics "$OUT/$TIER/run/metrics.json" \
  --out "$OUT/$TIER/report"
```

### 3. 阶梯晋级与停测规则

- **晋级条件**：`RUN_EXIT == 0` 且 `lc diagnose` 返回 `0`（结论为 `verified_lower_bound`），且副本无重启、无明显积压残留，方可进入下一档。
- **停测规则**：一旦某档触发熔断（`RUN_EXIT == 5`）或诊断结论为 `threshold_breached` / `invalid_measurement`，**立即停止继续加压**，以最后一个通过档确立本次的**可验证容量下界**，并依据报告顶部的六层排障与分接口 Span 热点做针对性优化。
- **优化后复测对比**：保持场景权重、目标速率、副本数与数据规模不变复测同一档，并用 `lc compare` 执行六维可比性门禁验证真实收益。
