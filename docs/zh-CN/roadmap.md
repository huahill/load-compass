# LoadCompass 分级路线与演进规划

[English](../en/roadmap.md) | **简体中文**

LoadCompass 将性能观测与容量验证划分为四个显式等级，避免把单次快照或模拟依赖结果误当作生产容量承诺。

| 阶段 | 要回答的问题 | 通过条件 | 结论边界 |
| --- | --- | --- | --- |
| **L0 · 观测** | 现有负载下资源花在哪里？ | 给出目标、数据来源、版本、采样口径、有效点覆盖率与缺口；严格区分快照、历史和合成演示。 | 不能据此推断最大容量或推荐扩容倍数。 |
| **L1 · 只读压测** | 哪些查询能在指定负载下稳定完成？ | 经审查的计划在预算内受控运行；证明实际到达率、业务正确率、阶段延迟拆解、六层资源状态、独立停测与跨运行可比回归。 | 只覆盖受测查询组合。 |
| **L2 · 隔离写入** | 写入与后台异步任务能否持续完成并排空清理？ | 在隔离资源中验证六域隔离、防误路由拒绝、受理与终态双口径、优雅排空、自动清理与残留归零。 | 模拟下游的容量不能外推到真实生产。 |
| **L3 · 全链路** | 多个真实服务协同时，瓶颈出现在哪里？ | 至少贯通 2 个真实隔离服务，关联请求、消息、重试与回调，给出逐跳耗时与主瓶颈定位、晚到回调拒绝、排空与残留归零记录。 | 必须显式披露仍在模拟的边界与生产环境差异。 |

## 阶段升级条件

- **L0 → L1**：先完成离线计划审查；远程非生产发压前须确认显式主机授权、预算上限与错误率/新鲜度停测保护。
- **L1 → L2**：证明凭据、数据库、缓存、队列、定时任务与外部调用均受控，误路由写入被拒绝，且清理后残留归零。
- **L2 → L3**：逐个替换模拟依赖为真实隔离服务；验证无标记与晚到回调拦截、消费者重启、重复投递及全链路排空。

---

## 版本演进路线图

`0.1.0` 已打通单文件原生异步发压引擎、L0–L3 安全契约、六层排除法诊断、数据库引擎指标（MySQL / PostgreSQL）、分布式链路归因（Tempo / Jaeger / Zipkin）、原生阶梯摸顶（`lc discover`）与宿主机/Pod 实时反压护栏、读写混合并发与多阶段状态 ID 传递、零 JS 容量曲线与 K8s 资源核定 HTML 报告，以及 `lc collect` 自动过滤与短窗采样打磨。后续按 `v0.2.0`–`v1.0.0` 里程碑继续演进全栈中间件与多语言运行时、多副本审计与 MCP 集成、集群级分片发压及多架构云原生生态分发。

### 里程碑任务索引（便于 Agent 按项迭代）

下表每一项均为独立可验收增量。后续让 Agent 推进开发时，只需直接指定编号（如“实现 `M3.1`”）；实现时须保持既有 CLI 与 JSON Schema 向后兼容，在 `tests/integration.rs` 补充离线合成测试，并在完成后同步更新 `docs/en/roadmap.md` 与 `docs/zh-CN/roadmap.md` 状态。

| 编号 | 目标版本 | 演进项 | 主要涉及模块 | 离线验收门禁 | 状态 |
| --- | --- | --- | --- | --- | --- |
| `M2.1` | `v0.1.0` | `lc discover` 安全阶梯摸高 + 宿主机/Pod 实时背压熔断 | `src/cli.rs`, `src/discover.rs`, `src/engine.rs`, `src/cluster.rs`, `src/prometheus.rs` | 合成 K8s/Prom 阶梯测试在宿主机 CPU 触阈时自动安全停阶并输出拐点 | `[x]` |
| `M2.2` | `v0.1.0` | 原生读写混合并发（L1 + L2）与多阶段状态 ID 传递 | `src/planning.rs`, `src/engine.rs`, `src/diagnosis.rs` | 本机回环读写并发与 `CREATE -> STOP -> DELETE` 状态串联且残留归零 | `[x]` |
| `M2.3` | `v0.1.0` | 阶梯容量曲线与 K8s 资源核定建议卡（HTML 报告） | `src/report.rs`, `templates/discovery.html`, `src/i18n.rs`, `src/cli.rs` | 离线中英文报告零 JS 渲染甜点上限、拐点及日常/高峰资源配置表 | `[x]` |
| `M2.4` | `v0.1.0` | `lc collect` 自动过滤 sidecar/非 Prom 服务与短窗口采样优化 | `src/cluster.rs`, `src/prometheus.rs`, `src/diagnosis.rs` | 多容器 Pod 与多服务监控模拟用例无歧义采集，避免健康短窗误报 `inconclusive` | `[x]` |
| `M3.1` | `v0.2.0` | Redis 与消息队列（Kafka / RabbitMQ / RocketMQ）引擎诊断 | `src/middleware.rs`, `src/prometheus.rs`, `src/diagnosis.rs`, `src/report.rs` | 合成 Exporter 夹具准确检出缓存命中/驱逐或 MQ 积压主瓶颈 | `[x]` |
| `M3.2` | `v0.2.0` | 多语言第六层运行时信号（Go / Node.js / Python / Rust / .NET 及自定义画像） | `src/signal_profiles.rs`, `src/prometheus.rs`, `src/diagnosis.rs`, `src/report.rs` | 合成运行时 PromQL 夹具准确分类 GC / Event Loop / Worker 饱和 | `[x]` |
| `M3.3` | `v0.2.0` | 原生 HTTP/2 与 gRPC 发压 | `src/grpc.rs`, `src/planning.rs`, `src/engine.rs` | 回环 HTTP/2 与 gRPC 测试保留阶段计时与 W3C `traceparent` 透传 | `[x]` |
| `M3.4` | `v0.2.0` | 可选只读应用 CPU Profiling 摘要联动（`pprof` / Pyroscope / 折叠栈） | `src/profiling.rs`, `src/cli.rs`, `src/diagnosis.rs`, `src/report.rs` | 纯应用 CPU 饱和时离线火焰图夹具正确挂接热点函数排行 | `[x]` |
| `M4.1` | `v0.3.0` | 多副本扩展线性度审计（`1 -> 2 -> N` 副本对比） | `src/regression.rs`, `src/cli.rs`, `src/report.rs`, `templates/comparison.html` | 合成单/双副本对比可识别亚线性扩展与共享热点并发争用 | `[x]` |
| `M4.2` | `v0.3.0` | 内置 MCP Server 模式（`lc mcp`） | `src/cli.rs`, `src/mcp.rs` | 离线 stdio JSON-RPC 集成测试覆盖 `observe`/`plan`/`diagnose`/`compare` | `[x]` |
| `M4.3` | `v0.3.0` | 开箱即用 GitHub Actions / GitLab CI 回归门禁模板 | `examples/`, `docs/` | 合成回归流程在性能退化时非零退出并生成 PR/MR 摘要 | `[ ]` |
| `M5.1` | `v0.4.0` | 无状态分片分布式发压（`lc run --shard i/N`）与 `lc merge` | `src/cli.rs`, `src/engine.rs`, `src/compare.rs` | 多分片离线合并与单机四层口径及延迟分位精度一致 | `[ ]` |
| `M5.2` | `v0.4.0` | 渐进式去 Mock 与影子流量 L3 全链路手册与示例 | `examples/`, `docs/`, `skills/load-compass/` | 合成 L3 影子路由与重试风暴夹具通过 `lc plan`/`diagnose` | `[ ]` |
| `M6.1` | `v1.0.0` | `linux-arm64` / `macos-x86_64`、官方镜像与 `crates.io`/`krew`/`brew` | `.github/workflows/release.yml`, `Cargo.toml`, `Dockerfile`, `packaging/`, `xtask/` | 全平台发布流与包管理器元数据通过 CI 校验 | `[x]` |

### `v0.1.0`（`M2.x`）— 安全阶梯摸高、混合场景与自动资源核定（已完成）

目标：消除摸高与混合压测时的手工拼脚本痛点，并把阶梯实测数据直接转化为可落地的 Kubernetes 资源申请结论。

- **原生阶梯摸高（`lc discover`）与服务端实时背压熔断**（`M2.1`，已完成）：
  - 支持声明阶梯到达速率（`--rates 50,100,160,220`）自动探测**甜点上限（Sweet Spot）**与**饱和拐点（Saturation Knee）**，替代一刀切的固定静态速率墙。
  - 在客户端护栏（错误率、P95 延迟、指标停滞）之外引入**宿主机/容器实时背压熔断**（`--max-host-cpu-ratio`、`--max-pod-memory-ratio`），支持 `--telemetry-url` 或 `--kubeconfig` Service Proxy 数据源。
- **原生读写混合并发与有状态多阶段生命周期编排**（`M2.2`，已完成）：
  - 支持在单份计划中并发运行多组 `workloads`（例如 L1 加权读混合与 L2 异步写并发施压），汇总到同一份诊断报告并输出 `by_workload` 分流指标。
  - 支持在 L2/L3 场景中声明顺序 `phases`，通过 `export_pool` / `from_pool` 与 `{{pool.<name>}}` 跨阶段传递资源 ID（如 `CREATE → STOP → DELETE`），统一完成排空、清理、残留归零核验与 `by_phase` 统计。
- **容量曲线与 K8s 资源核定卡（Capacity & Sizing Summary）**（`M2.3`，已完成）：
  - `lc discover` 与 `lc report --discovery` 自动渲染纯离线零 JS 的内联 SVG 阶梯吞吐/延迟与宿主机/Pod 资源曲线，显式标注**甜点上限**与**饱和拐点**。
  - 自动输出可直接用于容量评审与资源申请的核定表（日常双副本 HA 基线 vs 高峰 HPA 弹性 `requests`/`limits`、HTTP QPS 与业务 TPS 换算以及 Mock 依赖边界披露）。
- **`lc collect` 自动发现与短窗口采样打磨**（`M2.4`，已完成）：
  - 自动过滤常见非业务 sidecar 容器（代理、写保护网关、exporter）与非 Prometheus Server / headless 服务，减少手工指定参数。
  - 支持更短采样窗口（`--minutes 2..120`、`--step-seconds 5..300`）与细粒度 `rate()` 窗口，消除健康 45–60s 压测在 `step <= 15s` 下的 `SERVICE_COARSE_SAMPLING`（`inconclusive`）误报。

### `v0.2.0`（`M3.x`）— 中间件、多语言运行时与协议栈扩展

目标：将第六层诊断从“JVM + 关系型数据库”扩展为云原生全栈服务的通用诊断能力。

- **缓存与消息队列引擎诊断**：
  - 内置零凭据自动发现与瓶颈归因：覆盖 **Redis**（`redis_exporter`：命中率、驱逐、慢日志、内存碎片、阻塞客户端）与**消息队列**（Kafka / RabbitMQ / RocketMQ 消费积压 Lag、分区倾斜、Broker I/O）。
- **多语言应用运行时识别**：
  - 在现有 JVM / HikariCP 基础上，内置 **Go**（GC 停顿、Goroutine、调度延迟）、**Node.js**（Event Loop Lag、堆内存压力）、**Python**（Worker 队列积压）与 **Rust**（Tokio 运行时指标）的标准 Prometheus 指标识别。
- **原生 HTTP/2 与 gRPC 发压**：
  - 基于现有 `hyper` + `tokio` 引擎扩展 HTTP/2 多路复用与 gRPC 调用支持，保留微秒级阶段计时与 W3C 链路头透传。
- **可选应用级 CPU Profiling 联动**：
  - 当六层诊断确认是纯应用侧 CPU 热点且 SQL / 下游占比极低时，支持按需拉取只读火焰图摘要（`pprof`、Async-Profiler 或 Pyroscope），将热点函数纳入诊断报告。

### `v0.3.0`（`M4.x`）— 多副本扩展审计、CI 性能门禁与 AI Agent 原生集成

目标：强化“自动化定位 + 回归防退化 + Agent 闭环”核心护城河。

- **多副本线性扩展性审计（`1 → 2 → N` 副本对比）**：
  - 自动对比单副本与多副本吞吐增益与尾延迟变化，专门暴露单副本无法复现的多副本并发缺陷（如无租约定时轮询竞态、分布式锁争抢、共享热点行锁）。
- **内置 MCP Server 模式（`lc mcp`）**：
  - 将 `observe`、`plan`、`discover`、`diagnose`、`traces`、`compare` 暴露为标准 MCP 工具，让主流 Coding Agent 在严格安全护栏下自主闭环执行“基线观测 → 压测摸高 → 定位瓶颈 → 修改代码 → 回归验证”。
- **开箱即用的 CI/CD 性能守门员模板**：
  - 提供标准 GitHub Actions / GitLab CI 模板，基于 `lc compare` 的六维可比性门禁在 PR / MR 上自动评论六层诊断与调参变更摘要。

### `v0.4.0`（`M5.x`）— 集群级无状态分片发压与渐进式 L3 全链路

目标：在不引入常驻控制面的前提下，平滑扩展至集群级大并发与多服务真实全链路演练。

- **无状态分片分布式发压（`lc run --shard i/N` + `lc merge`）**：
  - 通过标准 Kubernetes `Job` 并发拉起 `N` 个 `lc` 分片 Pod，突破单机发压上限以覆盖真实 Ingress、多节点网络与数千至数万 QPS 集群场景；压测结束后用 `lc merge` 离线合并 HDR 延迟直方图、四层流量口径与慢链路样本，无缝衔接 `lc diagnose` 与 `lc report`。
- **渐进式去 Mock 与影子流量 L3 实践套件**：
  - 沉淀从“全链只读 → 核心下游独立沙盒去 Mock → 压测染色头 + 影子库/影子队列”的标准化 L3 模板与跨服务超时、重试风暴、背压传导归因规则。

### `v1.0.0` — 全平台云原生分发与稳定 Schema 契约

- **全架构二进制与官方极简容器镜像**：
  - 补齐 `linux-x86_64`、`linux-arm64`、`macos-arm64`、`macos-x86_64`、`windows-x86_64` 全平台产物，并同步发布官方轻量镜像（`ghcr.io/huahill/load-compass`），在 K8s 集群内一条 `kubectl run` 即可零准备发压。
- **主流包管理器全覆盖**：
  - 上架 `crates.io`（内置 `cargo-binstall` 元数据）、`kubectl krew`（`kubectl lc`）、Homebrew Tap、Winget、Scoop 与 Rustyard。
- **JSON Schema v1 长期稳定承诺**：
  - 固化向后兼容的 `plan`、`execution`、`summary`、`traces`、`diagnosis`、`compare` 数据契约，便于外部平台集成。

---

## 坚持不做的边界（产品红线）

为保持 LoadCompass 锐利、可信且零运维负担，明确不引入以下方向：

1. **不做常驻控制面或自建时序数据库**：坚持无状态单文件 CLI，复用集群既有监控与追踪后端，产出独立可归档的离线证据。
2. **不引入任意编程语言脚本引擎**：坚持可离线审查的声明式 JSON 规格；超复杂动态脚本与非标准协议场景留给 `k6`、`Locust` 等脚本型工具。
3. **不输出失真容量承诺**：宁可严格返回 `inconclusive` 或 `invalid_measurement`，也绝不拿模拟依赖、发压机触顶或未核验终态的 `202 Accepted` 外推生产容量。
