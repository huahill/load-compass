# LoadCompass 完整使用指南

[English](../en/guide.md) | **简体中文**

本指南覆盖 LoadCompass（`lc` / `loadcompass`）的全部命令、L1–L3 计划字段、守卫停测、诊断结论与退出码约定。

---

## 1. 命令与退出码一览

| 命令 | 用途 | 退出码 |
| --- | --- | --- |
| `lc demo --out <目录>` | 渲染合成 L0 基线 HTML + JSON | `0` 成功，`2` 参数/目录错误 |
| `lc observe --config <配置> --data <目录> --out <目录>` | 离线分析脱敏 K8s/Prometheus 导出 | `0` 成功，`2` 输入错误 |
| `lc collect (--kubeconfig <文件> \| --telemetry-url <URL>) ... --out <目录>` | 在线只读采集 K8s 快照或 Prometheus 历史（支持 `--signal-profile <JSON>` 自定义中间件/运行时/网关信号） | `0` 成功，`2` 权限/参数错误 |
| `lc plan --spec <JSON> --out <目录>` | 离线安全审查 L1 / L2 / L3 计划（零请求） | `0` ready/review，`3` blocked，`2` 无效输入 |
| `lc quick <URL> [-r <rps>] [-d <秒>] [-p <协议>] [--warmup] [-o <目录>]` | 一行命令零配置只读快测（仅允许 `GET`/`HEAD`；省略 `-o/--out` 直接终端输出结构化卡片，指定则落盘 `plan.json` / `execution.json` / `metrics.json`） | `0` 通过，`5` 守卫主动停测，`4` 失败/超时，`2` 输入无效 |
| `lc run --plan <plan.json> --scenario <名称> --base-url <origin> [--shard i/N] [--warmup] --out <目录>` | 经内置 Rust 原生异步引擎执行 `ready` 计划（支持 `http1`/`http2`/`http3`/`grpc`/`sse`/`websocket`、单流 `steps`、并发 `workloads`、状态化 `phases` 与实时进度，`-q` 可静默） | `0` 通过，`5` 守卫主动停测，`4` 失败/超时，`2` 输入无效 |
| `lc merge --input <分片目录>... --out <目录>` | 离线归并完整 `1..=N` 无状态分片产物（HDR 延迟直方图、四层账本、`error_breakdown` 与最大发压机负载） | `0` 通过，`5` 停测，`4` 失败，`2` 输入无效 |
| `lc discover --plan <plan.json> --scenario <名称> --base-url <origin> --rates <r1,r2,...> --out <目录>` | 带客户端守卫与宿主机/Pod 实时反压护栏（`--telemetry-url` 或 `--kubeconfig`）的阶梯摸顶压测，自动标记甜蜜点与饱和拐点 | `0` 成功，`2` 输入无效 |
| `lc traces --execution <exec.json> (--kubeconfig <文件> --trace-namespace <ns> --trace-service <svc> \| --backend-url <url>) --out <目录>` | 只读拉取 Grafana Tempo / Jaeger / Zipkin 慢请求链路并聚合内部 Span | `0` 成功，`2` 权限/参数错误 |
| `lc profile (--input <文件> \| --backend-url <URL> \| --kubeconfig <文件> ...) --out <目录>` | 解析离线 Pyroscope / `pprof -top` / 折叠栈火焰图或只读查询 Pyroscope 历史 CPU 热点 | `0` 成功，`2` 权限/参数错误 |
| `lc diagnose --execution <exec.json> [--service <sum.json>] [--dep-service <规格>] [--dependencies <deps.json>] [--criteria <crit.json>] [--traces <traces.json>] [--profile <prof.json>] --out <目录>` | 纯离线对齐时间窗、六层排障、内部 Span 与 CPU 热点归因、冷启动提示与容量下界 | `0` verified_lower_bound，`3` 未达标/失真/证据不足，`2` 无效输入 |
| `lc report (--diagnosis [标签=]<diag.json>... [--metrics <metrics.json>] [--title <标题>] [--prod-replicas <N>] [--user-rpm <M>] \| --discovery <discovery.json>) --out <目录>` | 渲染零 JS 单文件离线 HTML 报告（单场景诊断、多场景综合汇报一页纸摘要或阶梯容量曲线与资源核定报告） | `0` 成功，`2` 无效输入 |
| `lc compare --baseline <基线> --candidate <候选> [--mode regression\|scaling] --out <目录>` | 六维可比性前置门禁、回归判定与 `1 -> 2 -> N` 多副本扩展线性度审计 | `0` no_regression/scaling_linear，`3` 退化/亚线性/不可比，`2` 无效输入 |
| `lc mcp` | 严格只读/离线的 stdio JSON-RPC 2.0 MCP Server（向 Agent 暴露 `lc_demo`/`lc_observe`/`lc_plan`/`lc_diagnose`/`lc_report`/`lc_compare`/`lc_profile`） | `0` 成功，`2` 错误 |

> **输出语言（`--lang`）**：报告与诊断语言默认自动跟随操作系统与终端区域设置（中文环境默认输出简体中文，其余环境输出英文）。可随时通过 `--lang en|zh`（最高优先级）或环境变量 `LC_LANG=en|zh` 显式覆盖（完整优先级：`--lang` > `LC_LANG` > `LC_ALL` / `LC_MESSAGES` / `LANGUAGE` / `LANG` > 系统语言 > `en`）。

---

## 2. L0 · 只读资源基线与接口流量占比采集

### L0 标准压测前置检查（发压前必做）

在发起任何 L1 压测前，先运行一次短窗口只读采集，核验副本稳定性、容器限额、监控覆盖与只读接口流量占比：

```sh
out=$(mktemp -d)
lc collect \
  --kubeconfig /path/to/nonprod.kubeconfig \
  --environment staging \
  --namespace app-ns \
  --deployment catalog \
  --container api \
  --prom-namespace monitoring \
  --minutes 30 \
  --step-seconds 15 \
  --out "$out/l0-30m"
```

在 `$out/l0-30m/summary.json` 中确认 4 项前置条件：
1. **副本与版本稳定**：`desired == ready == available`，期间无滚动发布。
2. **容器限额一致**：所有副本均已配置一致的 CPU / 内存 `limits`。
3. **监控能力齐全**：确认 cAdvisor 与 kube-state-metrics 已采集；如需诊断应用内部瓶颈，确认 JVM / HikariCP 或应用 HTTP 指标已接入。
4. **接口流量权重**：若输出了 `endpoint_shares`，优先直接用真实读接口比例配置 L1 混合权重。

使用短窗口历史采集（`--minutes 2..120`，`--step-seconds 5..300`）时，自动过滤常见非业务 sidecar 容器及非 Prometheus Server / headless Service，并启用后端诊断增强：
- 历史容器 CPU / 内存限额（`kube_pod_container_resource_limits`）
- 容器 CFS CPU 限流比例（`container_cpu_cfs_throttled_periods_total`）
- Pod 网络丢包与容器重启计数
- 匿名化宿主机节点 CPU 饱和度（`kube_pod_info` + `node_cpu_seconds_total`）
- 运行时信号（JVM GC 停顿、阻塞/等待线程数、HikariCP 活跃比与排队等待）
- **多标准只读 HTTP 接口流量占比**：自动适配 OpenTelemetry（`http_server_request_duration_seconds_*`）、Micrometer（`http_server_requests_seconds_*`）或通用 Prometheus HTTP 指标，输出脱敏路径模板与 L1 混合权重建议。

---

## 3. L1 · 只读计划、快速探测、运行时认证头与加权混合

单接口示例见 [examples/l1.1-plan.example.json](../../examples/l1.1-plan.example.json)，可直接复制套用的**多接口加权混合标准模板**见 [examples/l1-weighted-mix.example.json](../../examples/l1-weighted-mix.example.json)。

### 零配置只读快速探测（`lc quick`）

无需手写 `spec.json` 或先建目录，一条命令即可对单个只读接口发起受护栏保护的快速压测并直接在终端输出卡片：

```sh
# 直接在终端输出结构化汇总卡片（支持位置参数 <URL> 或 --url <URL>）
lc quick http://127.0.0.1:8080/api/items?page=1 -r 20 -d 10 --expect-contains '"items"'

# 可选：传入 -o/--out 落盘标准产物，继续衔接 lc diagnose 与 lc report
out=$(mktemp -d)
lc quick http://127.0.0.1:8080/api/items?page=1 -r 20 -d 10 --warmup -o "$out/quick"
```

- **内置安全护栏**：`lc quick` 严格仅允许 `GET`/`HEAD`（拒绝任何写方法），支持 `-p/--protocol http1|http2|http3|sse|websocket`（`http3` 强制要求 `https://`）、`--warmup`（自动稳态收敛预热，不计入正式稳态统计）与可选 `--ca-cert <PEM>`（向纯 Rust `rustls` 追加内部非生产 CA 证书，绝不跳过证书校验），默认开启 `--max-error-rate 0.05` 与 `--max-stale-seconds 10` 自动停测；默认仅允许本机回环，访问非生产远程目标必须显式指定 `--allow-remote-host` 与非生产 `--environment`，并支持通过 `--header-from-env HEADER=LC_ENV_VAR` 传入运行时鉴权头（零凭据落盘）。
- **终端即看或无缝衔接诊断报告**：省略 `-o/--out` 时直接打印中英文终端卡片且零文件落盘；指定 `-o/--out <目录>` 时输出标准的 `plan.json`、`execution.json`、`metrics.json` 与 W3C `slow_traces`，可直接交给 `lc diagnose`、`lc traces` 与 `lc report`。支持 `--expect-json-path <$.path> --expect-json-type <type>` 或 `--expect-contains <文本>` 业务断言。

### 运行时认证头（`headers_from_env`，零凭据落盘）

凭据值**绝不**写入计划、脚本、指标或报告。在场景或步骤级通过 `headers_from_env` 声明 `LC_*` 环境变量名即可：

```json
{
  "name": "authenticated-browse",
  "headers_from_env": {
    "Authorization": "LC_AUTH_TOKEN",
    "X-Tenant-Id": "LC_TENANT_ID"
  },
  "steps": [ ... ]
}
```

执行 `lc run` 前先 `export LC_AUTH_TOKEN="Bearer ..."`。缺失变量会在发起任何请求前被拦截且只输出变量名；`--dry-run` 无需设置真实凭据。

### 多接口加权混合（`selection: "weighted"`）

在场景中设置 `"selection": "weighted"` 并为各步骤配置正整数 `"weight"`，即可按确定性平滑加权调度分发请求（跨次回归比例严格可复现）：

```json
{
  "name": "mixed-read",
  "selection": "weighted",
  "steps": [
    { "name": "list", "method": "GET", "path": "/api/items", "effect": "read", "weight": 60, "assertions": [...] },
    { "name": "detail", "method": "GET", "path": "/api/items/1", "effect": "read", "weight": 30, "assertions": [...] },
    { "name": "stats", "method": "GET", "path": "/api/stats", "effect": "read", "weight": 10, "assertions": [...] }
  ]
}
```

`lc diagnose` 与 `lc report` 自动输出分接口请求占比、业务成功率、P50/P95 延迟与 TTFB。

### 受控执行、分布式链路追踪与非生产远程门禁

- `lc run` 默认开启按目标 Origin 复用的**连接池与多路复用**，并在全协议上统一采用纯 Rust `rustls` TLS 栈（场景/步骤/负载流/阶段支持 `"protocol": "http1" | "http2" | "http3" | "grpc" | "sse" | "websocket"`，涵盖 HTTP/1.1 Keep-Alive、HTTP/2 ALPN/`h2c`、零 `protoc` gRPC 一元调用、原生 HTTP/3 QUIC 多路复用、SSE 流式压测（含 TTFT 首事件延迟、`sse_metrics` 与 `sse_events_min` 断言）以及 `ws://`/`wss://` WebSocket 压测（含消息 RTT 与 `websocket_metrics`））。可通过 `load.warmup: true` 或 `--warmup` 开启自动稳态收敛预热（未开启时 `lc diagnose` 会自动检出冷启动毛刺并给出提示）；在 `lc quick` / `lc run` / `lc discover` 中可通过 `--ca-cert <PEM>` 信任非生产内部 CA（始终保持严格证书校验）；如需专门压测网关建连/TLS 握手能力，可传入 `--no-keepalive` 强制每次请求新建短连接。
- `lc run` 默认自动为每次请求注入标准 W3C Trace Context `traceparent: 00-<trace_id>-<span_id>-01` 请求头，并自动将最慢的 Top-N 请求 `trace_id` 写入 `execution.json`（`summary.slow_traces`）；如需关闭可传入 `--no-trace-w3c`。
- 使用 `lc traces --execution <execution.json> --kubeconfig <文件> --trace-namespace <ns> --trace-service <svc> --out <目录>`（或 `--backend-url <http(s)://...>`）可经 K8s API Service Proxy（免端口转发）或直连方式只读拉取 **Grafana Tempo**（OTLP JSON）、**Jaeger** 或 **Zipkin v2** 链路并聚合脱敏内部 Span；在 `lc diagnose` 中传入 `--traces <traces.json>` 即可在离线 HTML 报告中直接标出最慢 SQL、下游 RPC 热点（`TRACE_SPAN_BOTTLENECK`）与疑似 `N+1` 循环调用。
- 默认仅允许本机回环地址（`localhost`、`127.0.0.1`、`[::1]`）。
- 面向授权非生产测试目标时，必须显式提供精确匹配的 `--allow-remote-host <host>` 并同时开启 `--max-error-rate` 与 `--max-stale-seconds`（自动拒绝 `prod` / `production` / `prd` / `live` 环境别名）。
- 可选 `--max-p95-latency-ms` 在最近窗口（≥20 样本）P95 超限时实时自动熔断。

### L1 多接口阶梯压测标准流程（T1 → T2 → T3）

任何 Kubernetes + HTTP 服务均可直接套用以下标准阶梯流程（完整可执行命令模板见 [L0/L1 标准化操作手册](../../skills/load-compass/references/l1-playbook.md)）：

1. **按档位准备规格**：复制 [examples/l1-weighted-mix.example.json](../../examples/l1-weighted-mix.example.json) 生成阶梯档位（如 `T1: 10 req/s × 60s, max_concurrency 20` → `T2: 25 req/s × 60s, max_concurrency 50` → `T3: 50 req/s × 60s, max_concurrency 100`）。建议满足 `max_concurrency >= 目标速率 × SLO_P95(秒) × 2`，避免发压机并发提前触顶失真。
2. **逐档执行六步闭环**：
   - `lc plan --spec "$out/t1-spec.json" --out "$out/t1/plan"`（确认 `status == ready`）
   - `lc run ... --dry-run`（零流量校验）
   - `lc run ... --allow-remote-host "$HOST" --max-error-rate 0.05 --max-stale-seconds 10 --max-p95-latency-ms 1500`
   - 发压结束后立刻执行对齐主窗的 `lc collect --minutes 5 --step-seconds 10 --out "$out/t1/l0"`
   - 可选执行 `lc traces --execution "$out/t1/run/execution.json" ... --out "$out/t1/traces"`
   - 执行 `lc diagnose --execution ... --service ... --criteria ... [--traces ...] --out "$out/t1/diag"` 与 `lc report ... --out "$out/t1/report"`
3. **晋级与停测规则**：仅当 `lc run` 返回 `0` 且 `lc diagnose` 返回 `0`（`verified_lower_bound`）时才进入下一档；一旦触发熔断（退出码 `5`）或越线/失真，立即停止继续加压，以最后一个通过档确立可验证容量下界，结合报告中的分接口 Span 拆解定位优化点，优化后用 `lc compare` 同条件复测验证。

### 原生阶梯摸顶（`lc discover`）与容量核定报告

无需手写外层阶梯脚本，可直接用 `lc discover` 自动按阶梯加压并联动宿主机/Pod 实时反压护栏：

```sh
lc discover \
  --plan "$out/plan/plan.json" \
  --scenario browse \
  --base-url "https://$HOST" \
  --allow-remote-host "$HOST" \
  --rates 50,100,160,220 \
  --step-duration 45 \
  --cooldown-seconds 5 \
  --max-error-rate 0.01 \
  --max-stale-seconds 10 \
  --max-host-cpu-ratio 0.85 \
  --max-pod-memory-ratio 0.80 \
  --kubeconfig /path/to/nonprod.kubeconfig \
  --namespace app-ns \
  --prom-namespace monitoring \
  --out "$out/discover"
```

- 远程非生产目标如需突破静态速率上限，必须开启至少一项实时服务端反压护栏（`--max-host-cpu-ratio` 或 `--max-pod-memory-ratio`），并配置 `--kubeconfig` 或 `--telemetry-url` 数据源。
- `lc discover` 会输出每阶产物（`tier-01/`、`tier-02/`...）、`discovery.json`、`discovery.md` 以及纯离线零 JS 的 `report.html`（也可随时用 `lc report --discovery discovery.json --out <目录>` 重新渲染），内含阶梯吞吐/延迟与资源反压 SVG 曲线、甜蜜点与饱和拐点标记、QPS/TPS 换算以及日常 HA / 高峰期 HPA 资源核定表。

---

## 4. L2 · 隔离写入、读写混合并发与多阶段生命周期

完整示例见 [examples/l2-write-plan.example.json](../../examples/l2-write-plan.example.json)，跨项目通用接入与三端点隔离契约见 [L2/L3 隔离写入与全链路标准化手册](../../skills/load-compass/references/l2-l3-playbook.md)，开箱即用的 K8s 沙箱套件（共享 WireMock + 零代码防误路由 Nginx + 配置化清理 Sidecar + 目标 Deployment 模板）见 [examples/k8s-l2-sandbox/README.zh-CN.md](../../examples/k8s-l2-sandbox/README.zh-CN.md)。

顶层声明 `"level": "L2"` 与 `"isolation"` 契约：
1. **六域隔离声明**：`credentials`、`database`、`cache`、`queue`、`scheduler`、`external_calls` 全部必须为 `isolated`、`mock` 或 `blocked`（出现 `shared` 或 `unknown` 立即阻断）。
2. **发压前防误路由探针**（`isolation.misrouting_probe`）：发压前发送不带 `marker_header` 的探测写入（支持配置非凭据 `headers` 如 `Idempotency-Key`），未返回预期 `4xx` 拒绝则零发压中止。
3. **声明式写入、动态幂等头与异步轮询**：步骤支持安全 JSON 请求体与非凭据 `headers` 模板（例如 `"Idempotency-Key": "lc-{{run_id}}-{{iter}}"`，严禁凭据头名或敏感值，鉴权仍统一走 `headers_from_env` + `LC_*`）、`extract` 响应提取与 `poll` 状态轮询（含 `done_values`、`failed_values`、`timeout_ms` 与可选 `cancel`）。
4. **读写混合并发（`workloads`）与多阶段状态串联（`phases`）**：
   - 在场景中声明 `"workloads": [...]` 可在同一压测计划内并发运行多条独立速率流（如 L1 加权读混合 + L2 异步写入流），统一输出四层指标及分流统计（`summary.by_workload`）。
   - 在 L2/L3 场景中声明 `"phases": [...]` 可串联完整生命周期（如 `CREATE -> STOP -> DELETE`）：前序阶段通过 `"export_pool": {"pool": "env_ids", "from_extract": "env_id"}` 导出资源 ID 池，后续阶段通过 `"from_pool": "env_ids"` 与 `{{pool.env_ids}}` 占位符逐一消费，并汇总分阶段耗时统计（`summary.by_phase`）与统一排空、清理和零残留核验。
5. **双口径统计与自动清理**：独立统计 `lc_submit_ok` / `lc_submit_duration_ms` 与 `lc_terminal_ok` / `lc_completion_duration_ms`（支持 `--max-terminal-failure-rate` 自动停测），通过 `gracefulStop` 排空在途任务，在 `finally` 中自动调用 `isolation.cleanup` 并以 `isolation.residue_check` 核验残留归零。

---

## 5. L3 · 多服务全链路协同验证

完整示例见 [examples/l3-chain-plan.example.json](../../examples/l3-chain-plan.example.json)，渐进式去 Mock 与影子流量全链路实践套件（含重试风暴与背压离线夹具）见 [examples/l3-progressive-democking/README.zh-CN.md](../../examples/l3-progressive-democking/README.zh-CN.md)。

顶层声明 `"level": "L3"`，同时包含 `"isolation"` 与 `"chain"`：
1. **多服务拓扑门禁**：`chain.services` 至少包含 2 个 `real_isolated` 真实隔离服务，禁止 `shared` / `unknown`；仍在模拟的服务与 `environment_diffs` 强制在诊断与 HTML 报告中披露。
2. **全链路关联与晚到回调拦截**：每次迭代自动传播 `X-LoadCompass-Trace`（`<run_id>-<iter>`），发压前先以 `chain.late_callback_probe` 核验无标记/晚到回调会被 `4xx` 拒绝。
3. **逐跳瓶颈、超时与重试风暴归因**：排空后、清理前经 `chain.trace_query` 采集脱敏逐跳记录，聚合各服务 P50/P95/Max 延迟、端到端耗时占比、逐跳超时/背压拒绝、重试、重复投递与消费者重启，分别定位主瓶颈跳（`CHAIN_HOP_BOTTLENECK`）与跨服务重试风暴（`CHAIN_RETRY_AMPLIFICATION` / `CHAIN_RETRY_STORM`）。

---

## 6. 诊断结论、通用调优杠杆与可比性口径

- **四类结论**：`verified_lower_bound`（已验证稳定容量下界）、`threshold_breached`（突破 SLO 或生命周期阈值）、`invalid_measurement`（发压机饱和、并发触顶或安全探针未通过）、`inconclusive`（服务端时序或稳态窗覆盖不足）。
- **通用机制与参数调优杠杆（`tuning_recommendations`）**：`lc diagnose` 与 `lc report` 不绑定任何特定框架配置名，基于压测、运行时与链路证据自动归类输出五大通用调优杠杆（`concurrency_sizing` 并发度/消费槽位、`connection_pool` 连接池与 Keep-Alive、`batching_and_caching` 批处理/并行/缓存、`gateway_and_timeout` 入口队列与超时、`runtime_and_quota` 容器配额与运行时）。当 L2/L3 异步任务出现本地排队且底层资源仍有余量时，自动结合 Little's Law 与 70% 资源安全上限给出单副本推荐并发区间与停调红线；若底层资源已饱和，则显式发出“暂勿调大并发度”的反向护栏建议。
- **自定义实验参数快照与对比（`--param KEY=VALUE`）**：在 `lc run` 或 `lc diagnose` 中可重复传入脱敏的 `--param KEY=VALUE`（例如 `--param worker_capacity=12 --param db_pool_max=20`；自动拒绝 `password` / `token` / `secret` / `auth` 等敏感键名），用于记录任意项目特有机制的参数快照；`lc compare` 会自动输出 `parameter_changes` 调参变更对照表且不阻断六维可比性。
- **真实依赖与沙盒 Mock 观测并入（`--dep-service NAME[:KIND][:MODE]=SUMMARY_JSON`）**：在 `lc diagnose` 中可重复传入 `--dep-service`（例如 `--dep-service mysql:db=mysql-l0/summary.json --dep-service wiremock:mock=wiremock-l0/summary.json`），直接复用 `lc collect` 产出的标准 L0 `summary.json`。LoadCompass 会将真实数据库、缓存、消息队列或下游服务的 CPU、内存、CFS 限流与重启对齐到压测主窗，一旦真实依赖率先限流或饱和，直接提升为主瓶颈（`DEPENDENCY_BOTTLENECK`）并阻止盲目调大应用侧连接池；当沙盒 Mock 依赖（通过 `:mock` 显式标记或按 mock/stub 名称推断）自身出现 CPU/内存过载、CFS 限流、重启或报错时，直接判定为测试夹具失真（`MOCK_DEPENDENCY_SATURATED` → `invalid_measurement`，给出 `relieve_mock_dependency_fixture` 复测动作），避免误归因给被测服务。
- **未知业务峰值时的「定配额、阶梯摸底」原则**：如果上线前尚不清楚真实业务峰值，请先固定目标基线配额（应用与真实依赖均对齐目标规格，不要压不动就反复加 CPU/内存），优先用 L0 观测到的线上峰值或保守低档位起步，按阶梯逐步加压直至遇到首个真实瓶颈即停止——产出当前固定配置下的「可验证容量下界 + 过载保护表现」能力基线，再由业务决定是直接验收上线、做低成本代码/配置调优，还是确实需要扩容。
- **六维可比性门禁（`lc compare`）**：核验 `scenario_and_load`（含级别、混合权重与 L3 拓扑）、`revision`、`quota_and_replicas`、`data_scale`（未声明默认阻断，两侧均缺失时可经 `--allow-unverified-scale` 降级提示）、`sampling` 与 `dependencies`。

---

## 7. 多副本扩展审计、内置 MCP Server 与 CI/CD 回归门禁

LoadCompass 不绑定 Kubernetes，可在**任意环境**（物理机、虚拟机、Docker / Compose 或 Kubernetes）一致运行：

- **多副本水平扩展线性度审计（`lc compare --mode scaling`）**：在同一代码版本与单副本配额下对比 `1` 副本与 `2..N` 副本诊断报告，量化吞吐扩展效率（`scaling_linear` >= 85% 对比 `scaling_sublinear`），并自动检出单副本难以暴露的多副本并发争用（`SUBLINEAR_THROUGHPUT`、`TAIL_LATENCY_AMPLIFICATION`、`CONFLICT_OR_ERROR_AMPLIFICATION`、`DB_LOCK_AMPLIFICATION`、`CPU_EFFICIENCY_DROP`）。
- **内置 Stdio MCP Server（`lc mcp`）**：通过标准 JSON-RPC 2.0 stdio 向 Coding Agent 暴露严格只读/离线的分析工具（`lc_demo`、`lc_observe`、`lc_plan`、`lc_diagnose`、`lc_report`、`lc_compare`、`lc_profile`）；刻意不暴露远程发压（`run` / `discover`）与集群写操作，防止 Agent 绕过逐次人工授权：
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
- **开箱即用 CI/CD 回归门禁模板**：直接复制到仓库即可在性能退化时非零阻断 PR / MR（退出码 `3`），同时自动评论 `comparison.md` 摘要并归档零 JS HTML 报告：
  - GitHub Actions：[examples/ci/github-actions-regression.yml](../../examples/ci/github-actions-regression.yml)
  - GitLab CI：[examples/ci/gitlab-ci-regression.yml](../../examples/ci/gitlab-ci-regression.yml)

---

## 8. 集群级无状态分片发压与离线归并（`lc run --shard i/N` + `lc merge`）

无需常驻控制面，可在物理机/虚拟机多节点、Docker Compose 多 worker 或 Kubernetes Indexed `Job` 上横向扩展至万级 QPS：

```sh
# 并行拉起 N 个独立无状态分片（Kubernetes Indexed Job / Docker Compose / SSH 均可）
for i in 1 2 3 4; do
  lc run --plan plan/plan.json --scenario weighted-read \
    --base-url "http://127.0.0.1:8080" \
    --shard "${i}/4" --run-group "cluster-scale-1" \
    --out "out/shard-${i}" &
done
wait

# 离线归并完整 1..=N 分片为单份标准 execution.json + metrics.json
lc merge \
  --input out/shard-1 --input out/shard-2 \
  --input out/shard-3 --input out/shard-4 \
  --out out/merged

# 无缝接入标准离线诊断与报告
lc diagnose --execution out/merged/execution.json --out out/diag
lc report --diagnosis out/diag/diagnosis.json --metrics out/merged/metrics.json --out out/report
```

- **总量守恒与 HDR 直方图无损归并**：`lc run --shard i/N` 精确守恒目标到达率与总迭代数，使用步长映射保证 `{{iter}}` 全局互斥并在 `metrics.json` 中记录紧凑稀疏对数线性 HDR 直方图；`lc merge` 通过桶相加重算分位数（绝不平均分位数）、强校验 `1..=N` 完整性与时间窗重叠，并按秒取各分片发压机 CPU / 内存的**最大值**（任意单分片饱和即可触发 `GENERATOR_SATURATED`）。
