# LoadCompass · L2 / L3 隔离写入与全链路标准化手册

本手册给出**任何微服务（Java / Go / Node / Python / Rust）**可直接复用的 L2（隔离写入与异步任务）与 L3（多服务全链路）开箱即用接入方案。所有路径与名称均为合成示例，严禁指向生产或共享环境。

---

## 一、三端点通用隔离契约（跨项目复用，业务代码零侵入或极低侵入）

仓库自带开箱即用的 K8s L2 隔离沙箱清单套件：[examples/k8s-l2-sandbox/README.zh-CN.md](../../../examples/k8s-l2-sandbox/README.zh-CN.md)（含共享 WireMock、零代码 Nginx 防误路由 Sidecar、配置化清理 Sidecar 与目标 Deployment/ServiceMonitor 模板）。

LoadCompass 的 L2 / L3 只依赖标准 HTTP 契约，背后可由 **K8s 压测网关/Sidecar**、**共享公共 Starter** 或 **服务内 `@Profile("loadtest")` 薄适配层** 任意一种方式实现：

| 契约能力 | 协议约定 | 预期行为 |
| --- | --- | --- |
| **1. 防误路由门禁**（`misrouting_probe`） | 对写接口发一笔**不带 `X-LoadCompass-Run`**（但带合法 `Idempotency-Key` 等业务头）的探针请求 | 必须返回 `400` / `403` 拒绝；若被放行，LoadCompass 零发压直接中止（退出码 `4`） |
| **2. 按批次清理**（`cleanup`） | `DELETE /internal/loadtest/runs/{{run_id}}`（可带 `X-LoadCompass-Run` 与鉴权头） | 删除该 `run_id` 产生的所有表记录、异步工作流记录与配额占用，返回 `200` / `204` |
| **3. 残留归零核验**（`residue_check`） | `GET /internal/loadtest/runs/{{run_id}}/count` | 返回 `200` 及 `{"remaining": 0}`；任何非零值均判为隔离/清理缺陷 |

> **L3 额外增加 2 项契约**：
> - **晚到回调拒绝探针**（`chain.late_callback_probe`）：向回调接口发送无 `X-LoadCompass-Trace` / 未知 trace 的请求，必须返回 `4xx`。
> - **逐跳追踪查询**（`chain.trace_query`）：`GET /internal/loadtest/traces/runs/{{run_id}}` 返回该批次脱敏逐跳耗时数组（`$.traces`），用于定位跨服务主瓶颈跳（`CHAIN_HOP_BOTTLENECK`）。

---

## 二、外部重依赖 Mock 桩规范（防止 0ms 假压测）

当被测写链路依赖外部昂贵或不可控系统（如云资源编排、支付网关、第三方开户系统）时，通过配置把压测实例的下游 URL 指到独立 Mock 桩（如 WireMock / 轻量 HTTP Stub）：

1. **禁止全 0ms 瞬回**：为外部同步接口配置贴近线上的固定或分布延迟（例如 `50ms ~ 200ms`），否则压测无法暴露真实连接池、线程池与事务锁争用。
2. **模拟真实异步状态机**：对异步轮询类外部依赖，前 1~2 次轮询返回 `RUNNING`，后续返回 `SUCCEEDED`（也可按比例注入超时或失败验证补偿链路）。
3. **关闭后台定时清理任务**：在压测实例中禁用定时清理/回收调度器，满足 `isolation.dependencies.scheduler: "blocked"`，避免定时任务与压测清理互相干扰。
4. **纳入 Mock Pod 监控**：关闭无界请求日志留存（如 WireMock 的 `--no-request-journal`）并设置合理线程/容器配额；压测收尾时用 `lc collect` 一并采集 Mock Pod 的 L0 `summary.json`，通过 `--dep-service wiremock:mock=summary.json` 并入 `lc diagnose`，防止 Mock 过载污染压测结论。

---

## 三、L2 计划核心要点（支持 `Idempotency-Key` 动态安全头）

参考完整模板 [examples/l2-write-plan.example.json](../../../examples/l2-write-plan.example.json)：

- **鉴权凭据走 `headers_from_env`**（仅限 `LC_*` 环境变量，绝不落盘）。
- **幂等键等非凭据业务头走 `headers`**（支持 `{{run_id}}`、`{{iter}}`、`{{vu}}`、`{{trace_id}}`、`{{extracted.<var>}}` 模板，自动禁止任何凭据类头名或值）：
  ```json
  "headers": {
    "Idempotency-Key": "lc-{{run_id}}-{{iter}}"
  }
  ```
- **防“假 202”**：对 `effect: "async"` 步骤必须配置 `extract`（提取任务/工作流 ID）与 `poll`（轮询终态 `status_path`、`done_values`、`failed_values`、`timeout_ms` 与可选 `cancel`）。

---

## 四、标准执行闭环（L2 / L3 通用）

```sh
OUT=$(mktemp -d)
export LC_AUTH_TOKEN="Bearer <isolated-nonprod-token>"
HOST="isolated-lab.example.test"

# 1. 离线六域隔离安全审查（必须为 ready，含 shared/unknown 自动 blocked）
lc plan --spec "$OUT/l2-spec.json" --out "$OUT/plan"

# 2. 零流量演练校验
lc run --plan "$OUT/plan/plan.json" --scenario async-job-lifecycle \
  --base-url "https://${HOST}" --dry-run --out "$OUT/dry"

# 3. 受控执行（发压前自动跑防误路由探针，发压中监控终态失败率，收尾自动排空 + 清理 + 残留归零核验）
lc run --plan "$OUT/plan/plan.json" --scenario async-job-lifecycle \
  --base-url "https://${HOST}" \
  --allow-remote-host "$HOST" \
  --max-error-rate 0.05 \
  --max-terminal-failure-rate 0.05 \
  --max-stale-seconds 15 \
  --out "$OUT/run"

# 4. 对齐主窗采集 L0 资源/锁/连接池时序，按需拉取分布式链路，再离线诊断与出报告
lc collect --kubeconfig "$NONPROD_KUBECONFIG" --environment isolated-lab \
  --namespace loadtest-ns --deployment my-service --container api \
  --prom-namespace monitoring --minutes 5 --step-seconds 10 --out "$OUT/l0"

lc diagnose --execution "$OUT/run/execution.json" --service "$OUT/l0/summary.json" \
  --out "$OUT/diag"
lc report --diagnosis "$OUT/diag/diagnosis.json" --metrics "$OUT/run/metrics.json" \
  --out "$OUT/report"
```

---

## 五、渐进式去 Mock、影子流量 L3 与无状态分片扩展（M5）

当单服务 L2 已稳定达标，需要向多服务全链路或集群级高并发演进时，按以下两步平滑升级（裸机/虚拟机、Docker Compose、Kubernetes 均适用）：

1. **渐进式去 Mock 与影子路由 L3**：
   - 完整合成模板与重试风暴夹具见 [examples/l3-progressive-democking/README.zh-CN.md](../../../examples/l3-progressive-democking/README.zh-CN.md) 与 [l3-shadow-routing.example.json](../../../examples/l3-progressive-democking/l3-shadow-routing.example.json)。
   - 全链路透传 `X-LoadCompass-Run`（防误路由拒绝）、`X-LoadCompass-Shadow: true`（影子库/影子队列路由，禁止静默回落主库）与 `X-LoadCompass-Trace`（跨服务关联与晚到回调拦截）。
   - `lc diagnose` 自动区分单跳慢瓶颈（`CHAIN_HOP_BOTTLENECK`）与跨服务超时/背压级联引发的重试风暴（`CHAIN_RETRY_AMPLIFICATION` + `CHAIN_RETRY_STORM`），并强制披露剩余 Mock 与环境差异（`CHAIN_MOCK_BOUNDARY`）。
2. **集群级无状态分片发压（`lc run --shard i/N` + `lc merge`）**：
   - 多节点并行执行 `lc run --plan plan.json --scenario <name> --shard i/N --run-group <group> ...`，随后离线执行 `lc merge --input shard-1 ... --input shard-N --out merged` 合并四层账本、稀疏对数线性 HDR 直方图分位数及按秒取最大值的发压机余量，直接输入 `lc diagnose` 与 `lc report`。
