---
name: load-compass
description: 用 LoadCompass 对任意环境（裸机、虚拟机、Docker 或 Kubernetes）服务执行多技术栈资源基线观测（L0）、多协议（HTTP/1.1 · HTTP/2 · HTTP/3 · gRPC · SSE · WebSocket）分层压测、自动稳态预热、无状态分片归并、六层性能诊断、离线报告回归及隔离写入/全链路验证（L1–L3）。不调整资源配置，远程发压与写入需按当次明确授权与隔离门禁。
---

# LoadCompass · 负载罗盘 · 性能观测与分层验证

生成报告、图表、摘要和对话回复时，品牌名统一写作 **LoadCompass**。命令和 Skill 标识符保持原样。服务名等原始数据保持不变。

先区分观察现有负载（L0）、只读压测与回归（L1）、隔离写入与异步任务（L2）及多服务全链路（L3）。不要用快照代替历史峰值，或据此推荐扩容倍数。

- 在源码仓库中优先使用已构建的 `./target/release/lc`（或 `cargo run --quiet --bin lc --`）。在其他目录使用已安装的 `lc` 或 `loadcompass`，先用 `--help` 确认是 LoadCompass。路径以调用时的工作目录为准，产物保存在源码仓库之外。
- 演示时运行 `lc demo --out <新目录>`，标明数据为合成样例。
- 对本机或获授权非生产单个只读接口做零配置快测时，可直接运行 `lc quick <URL> [-r <rps>] [-d <秒>] [-p http1|http2|http3|sse|websocket] [--warmup] [--ca-cert <PEM>] [-o <新目录>]`（省略 `-o/--out` 直接在终端输出结构化卡片，指定 `-o/--out` 则落盘标准 `plan.json`/`execution.json`/`metrics.json`）。
- 执行 L0 基线观测与 L1 多接口加权阶梯压测（T1→T2→T3）时，按 [L0/L1 标准化操作手册](./references/l1-playbook.md) 与模板 `examples/l1-weighted-mix.example.json` 执行：先 L0 确认副本/限额/接口权重（支持 `--kubeconfig` 或直连 `--telemetry-url` + 可选 `--signal-profile`），再按阶梯逐档执行 `plan → dry-run → run（或 discover / --shard i/N + merge）→ collect → (可选 traces / profile) → diagnose → report`，任一档熔断或越线立即停止加压。
- 执行 L2 隔离写入或 L3 多服务全链路验证时，按 [L2/L3 隔离写入与全链路标准化手册](./references/l2-l3-playbook.md) 对齐三端点隔离契约（防误路由、按 `run_id` 清理、残留归零）与非凭据动态头模板（如 `Idempotency-Key: lc-{{run_id}}-{{iter}}`）。
- 需要审查候选场景（L1 只读、L2 隔离写入或 L3 多服务全链路）时，先准备脱敏的本地 JSON（运行时鉴权仅允许通过 `headers_from_env` 引用 `LC_*` 环境变量），再运行 `lc plan --spec <计划 JSON> --out <新目录>`。阅读 plan.json 和 review.md，blocked 计划不得执行。
- 需要执行已审查计划时，只对 status 为 ready 的 plan.json 使用 `lc run --plan <plan.json> --scenario <名称> --base-url <origin> [--warmup] [--ca-cert <PEM>] [--shard i/N] --out <新目录>`（内置纯 Rust 异步发压引擎，支持 HTTP/1.1 · HTTP/2 · HTTP/3 · gRPC · SSE · WebSocket，无需外部 k6 与 OpenSSL）。先加 `--dry-run` 校验执行配置。默认仅允许 localhost、127.0.0.1 或 [::1] 本机回环合成服务，禁止通过端口转发接入业务环境。面向获授权的非生产测试域名执行时，必须显式传入与 `--base-url` 主机名完全一致的 `--allow-remote-host <host>`，且同时开启 `--max-error-rate` 与 `--max-stale-seconds`（拒绝生产环境别名并施加更严格的速率/并发/总量上限）。L2/L3 运行前自动校验防误路由与晚到回调探针，并在收尾自动执行清理与残留归零核验；多节点分片压测后用 `lc merge --input <分片>... --out <新目录>` 离线归并 HDR 延迟与四层账本。
- 需要阶梯摸顶时，可使用 `lc discover --plan <plan.json> --scenario <名称> --base-url <origin> --rates <r1,r2,...> --out <新目录>`，并配合 `--max-host-cpu-ratio` / `--max-pod-memory-ratio`（基于 `--telemetry-url` 或 `--kubeconfig`）执行实时服务端反压保护。
- 守护运行建议同时指定 `--max-error-rate`（累计 HTTP 失败比例）和 `--max-stale-seconds`（有效指标无更新秒数），按需指定 `--max-p95-latency-ms`（最近窗口 ≥20 样本 P95 延迟超限停测）、`--max-terminal-failure-rate`（L2/L3 终态失败率超限停测）、`--stop-file` 和 `--poll-interval`。停止文件已存在会阻止启动，运行时可创建该文件或按 Ctrl+C。检查 execution.json 的 status、reason、exit_code 与同目录脱敏 metrics.json。主动停测返回 5，超时或执行失败返回 4。
- 需要拉取慢请求的内部 SQL / 下游 RPC 链路时，利用 `lc run` 默认自动注入的 W3C `traceparent` 与 `execution.json` 中记录的 `slow_traces`，运行只读命令 `lc traces --execution <execution.json> --kubeconfig <文件> --trace-namespace <ns> --trace-service <svc> --out <新目录>`（或 `--backend-url <url>`），自动兼容 Grafana Tempo（OTLP JSON）、Jaeger 与 Zipkin v2，生成 `traces.json` 与 `traces.md`。
- 需要做离线性能诊断时，运行 `lc diagnose --execution <execution.json> [--service <summary.json>] [--dependencies <deps.json>] [--dep-service <name[:kind][:mode]=summary.json> ...] [--criteria <criteria.json>] [--traces <traces.json>] [--profile <profile.json>] --out <新目录>`（其中 CPU 热点摘要可由 `lc profile` 从 Pyroscope / `pprof -top` / 折叠栈离线或只读生成）。对真实在用的中间件/数据库（如 MySQL、Redis、MQ）以及隔离沙盒里的 Mock 桩（如 WireMock，用 `--dep-service wiremock:mock=summary.json`），建议同步用 `lc collect` 采集其 L0 `summary.json` 并通过 `--dep-service` 并入诊断，既避免遗漏真实依赖侧 CPU/CFS 限流，也在 Mock 夹具自身过载时自动识别为测量失真（`MOCK_DEPENDENCY_SATURATED`）。当用户不知道真实业务峰值时，坚持「先固定目标基线配额 → 从 L0 峰值或保守低档位阶梯摸底 → 遇到首个真实瓶颈即停止并产出能力下界与过载保护评估」，不要陷入压不动就无限加配额的循环。该命令纯离线且不启动子进程，输出 `diagnosis.json` 和 `diagnosis.md`（覆盖六层排障、传输/HTTP 错误分布、冷启动提示、分接口延迟、内部 Span 热点与疑似 N+1、CPU 热点函数、L2 生命周期与 L3 逐跳瓶颈）。退出码 0 表示确立 `verified_lower_bound`，3 表示未达标、测量失真或证据不足，2 表示输入无效或目标不一致。
- 需要离线报告或跨运行回归/多副本扩展对比时，使用 `lc report (--diagnosis [标签=]<diagnosis.json>... [--metrics <metrics.json>] [--title <标题>] [--prod-replicas <N>] [--user-rpm <M>] | --discovery <discovery.json>) --out <新目录>` 生成独立无 JS `report.html`（传入多份 `--diagnosis` 时自动汇总生成面向管理层/非技术汇报的一页纸综合摘要 `suite.json` + `report.html`），或使用 `lc compare --baseline <base> --candidate <cand> [--mode regression|scaling] [--baseline-meta <meta>] [--candidate-meta <meta>] [--criteria <criteria>] [--allow-unverified-scale] --out <新目录>`。`compare` 核验场景、版本、配额、数据规模、采样、依赖与链路拓扑可比性；未提供 `data_scale` 默认阻断为 `not_comparable`（退出码 3），`no_regression`/`scaling_linear` 返回 0，`regressed`/`scaling_sublinear` 返回 3。
- 需要以 MCP Server 接入 Coding Agent 时，运行 `lc mcp`（仅暴露只读/离线分析工具，绝不暴露远程发压或集群变更）。
- 有本地导出时先查 [输入与指标约定](./references/baseline.md)。仅使用用户指定的可信数据目录。确认环境、工作负载、版本、容器和时间窗。输入应已脱敏，禁止读取 kubeconfig、凭据或原始请求日志。
- 运行 `lc observe --config <配置文件> --data <导出目录> --out <新目录>`。
- 仅在用户授权在线观测并明确环境、可信 kubeconfig 和命名空间后，根据 [只读采集](./references/collect.md) 运行 `collect`（支持 `--minutes` 短窗口、多标准 HTTP 流量占比与运行时/CFS/宿主机诊断）。多个环境分别执行并分别保存结果。只在指定命名空间内识别目标，监控命名空间需在授权范围内。不要根据本地文件存在或过去的配置推定本次授权。
- 报告引用 summary.json / diagnosis.json 的数值，给出 HTML 路径、数据来源和时间范围。区分每副本与总量、缺失与零、采样窗口与瞬时量，以及模拟边界与环境差异。
- 采集失败时说明缺失的权限、指标或目标信息。不得扩大查询范围、自动部署组件、回放请求、发起未授权压测、查库或改配置。分级契约与架构边界见 [分层说明](./references/roadmap.md)。
