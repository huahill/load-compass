# LoadCompass 总体架构、分级边界与产品红线

[English](../en/architecture.md) | **简体中文**

## 核心链路

```mermaid
flowchart LR
    A["CLI (lc / loadcompass)"] --> B["L0: demo / observe / collect"]
    A --> C["L1-L3: plan（离线安全审查）"]
    C --> D["L1-L3: quick / run [--shard i/N] / discover（内置 Rust 异步引擎）"]
    D --> M["merge（离线 HDR 直方图 + 四层账本归并）"]
    D --> T["traces（只读 Tempo / Jaeger / Zipkin 链路聚合）"]
    D --> P["profile（只读 Pyroscope / pprof / 折叠栈热点）"]
    B --> E["diagnose（离线六层 + 数据库/缓存/MQ/运行时 + Span + L2/L3 归因）"]
    M --> E
    T --> E
    P --> E
    E --> F["report（零 JS 单文件离线 HTML）"]
    E --> G["compare（--mode regression | scaling）"]
    A --> H["mcp（只读/离线 stdio JSON-RPC 2.0 服务）"]
```

## 模块职责

| 职责 | 实现入口 | 关键不变量 |
| --- | --- | --- |
| 命令行与编排 | `src/cli.rs`、`src/main.rs`、`src/bin/loadcompass.rs` | 无状态 CLI、仅写新目录（`0o700`）、统一退出码、单文件原生二进制 |
| L0 解析与校验 | `src/observations.rs` | 脱敏输入、K8s 单位换算、缺测保留不补零 |
| L0 在线只读采集 | `src/cluster.rs`、`src/prometheus.rs` | 仅限授权只读查询、自动过滤 sidecar/非 Prom 服务、多标准 HTTP 指标适配、MySQL/PostgreSQL 引擎诊断 |
| 中间件、运行时与网关画像 | `src/middleware.rs`、`src/signal_profiles.rs` | 环境无关声明式 PromQL 信号画像（`--signal-profile`）、强制 `{{scope}}` 与零凭据校验，内置 Redis、Kafka/RabbitMQ/RocketMQ、Elasticsearch/OpenSearch、MongoDB、Memcached、NGINX Ingress、Envoy 及 Go/Node.js/Python/Rust/.NET 运行时 |
| L1–L3 计划审查 | `src/planning.rs` | 零网络零子进程、仅允许 `LC_*` 运行时认证头、L2/L3 隔离与拓扑门禁、混合 `workloads` 与状态化 `phases` |
| 原生发压引擎、HTTP/2、HTTP/3、gRPC、SSE 与 WebSocket | `src/engine.rs`、`src/tls.rs`、`src/grpc.rs` | 内置 `tokio` + `hyper` + `quinn`/`h3` + `tokio-tungstenite` + 统一纯 Rust `rustls`（`ring` + `webpki-roots` + 系统根证书 + `--ca-cert`）恒定到达率引擎、HTTP/1.1 Keep-Alive、HTTP/2 ALPN/`h2c`、HTTP/3 QUIC 多路复用、零 `protoc` gRPC 一元帧、SSE 流式（TTFT 与事件统计）、WebSocket（`ws://`/`wss://` 消息 RTT）、自动稳态预热（`--warmup`）、脱敏 `error_breakdown`、W3C `traceparent` 注入与慢请求 `trace_id` 采集、微秒级阶段计时、实时停测守卫、防误路由与晚到回调探针、排空与残留归零核验 |
| 原生阶梯摸高 | `src/discover.rs` | 递增阶梯速率自动探测甜点上限与饱和拐点，串联客户端护栏与宿主机 CPU / Pod 内存实时反压熔断（`--telemetry-url` 或 `--kubeconfig`） |
| 无状态分片与离线 HDR 归并 | `src/merge.rs` | 速率/总迭代精确守恒（`--shard i/N`）、步长全局互斥 `{{iter}}`、纯 Rust 稀疏对数线性 HDR 直方图（最大相对误差 `< 0.4%`）、完整 `1..=N` 校验与按秒取 `max` 发压机余量防掩盖 |
| 分布式链路与 CPU Profiling 联动 | `src/tracing.rs`、`src/profiling.rs` | 只读拉取 Tempo（OTLP JSON）/ Jaeger / Zipkin v2 链路 Span（含 `N+1` 检出）及 Pyroscope / `pprof -top` / 折叠栈热点函数摘要 |
| 离线性能诊断 | `src/diagnosis.rs` | 四层流量口径、六层排障排除矩阵、数据库/缓存/MQ/网关/运行时及 Span/火焰图归因、五大通用机制调优杠杆（含异步队列公平性/饥饿检测）、L2 受理/终态双口径、L3 逐跳瓶颈与重试风暴/背压归因 |
| 报告、回归、MCP 与国际化 | `src/report.rs`、`templates/*.html`、`templates/partials/*.html`、`templates/report.css`、`src/regression.rs`、`src/mcp.rs`、`src/i18n.rs` | `src/report.rs` 仅组装强类型数据 ViewModel，所有卡片/表格/布局均由编译期 Askama 模板与局部模板渲染、零 JS 严格 CSP HTML、六维回归与多副本扩展线性度审计（`--mode scaling`）、严格只读/离线 stdio MCP Server（`lc mcp`）、集中式 `--lang en\|zh` 双语渲染 |

---

## L0–L3 分级边界与阶段升级门禁

LoadCompass 将性能观测与容量验证划分为四个显式等级，避免把单次快照或模拟依赖结果误当作生产容量承诺。

| 阶段 | 要回答的问题 | 通过条件 | 结论边界 |
| --- | --- | --- | --- |
| **L0 · 观测** | 现有负载下资源花在哪里？ | 给出目标、数据来源、版本、采样口径、有效点覆盖率与缺口；严格区分快照、历史和合成演示。 | 不能据此推断最大容量或推荐扩容倍数。 |
| **L1 · 只读压测** | 哪些查询能在指定负载下稳定完成？ | 经审查的计划在预算内受控运行；证明实际到达率、业务正确率、阶段延迟拆解、六层资源状态、独立停测与跨运行可比回归。 | 只覆盖受测查询组合。 |
| **L2 · 隔离写入** | 写入与后台异步任务能否持续完成并排空清理？ | 在隔离资源中验证六域隔离、防误路由拒绝、受理与终态双口径、优雅排空、自动清理与残留归零。 | 模拟下游的容量不能外推到真实生产。 |
| **L3 · 全链路** | 多个真实服务协同时，瓶颈出现在哪里？ | 至少贯通 2 个真实隔离服务，关联请求、消息、重试与回调，给出逐跳耗时、主瓶颈与重试风暴定位、晚到回调拒绝、排空与残留归零记录。 | 必须显式披露仍在模拟的边界与生产环境差异。 |

### 阶段升级条件

- **L0 → L1**：先完成离线计划审查；远程非生产发压前须确认显式主机授权、预算上限与错误率/新鲜度停测保护。
- **L1 → L2**：证明凭据、数据库、缓存、队列、定时任务与外部调用均受控，误路由写入被拒绝，且清理后残留归零。
- **L2 → L3**：逐个替换模拟依赖为真实隔离服务（独立沙盒或染色头影子路由资源）；验证无标记与晚到回调拦截、消费者重启、重复投递及全链路排空。

---

## 环境无关与多语言观测适配原则

- **任意环境一致运行**：同时支持裸机 Linux、虚拟机、Docker / Compose 与 Kubernetes。直连观测（`--telemetry-url`、`--backend-url`）、声明式 `--signal-profile` JSON 与无状态分片发压（`--shard i/N` + `lc merge`）均零 K8s 强绑定，Kubernetes Service Proxy 为纯可选集成。
- **第 1～5 层完全与语言和框架无关**：发压机余量、HTTP/1.1 · HTTP/2 · HTTP/3 · gRPC · SSE · WebSocket 阶段耗时拆解、容器/宿主机 CPU/内存/限流/网络指标直接适用于 Java、Go、Node.js、Python、Rust、.NET 等任意服务。
- **第 6 层标准优先自动探测 + 声明式扩展**：内置 OpenTelemetry / Micrometer / Prometheus HTTP 指标、JVM/HikariCP、Go、Node.js、Python、Rust/Tokio、.NET、关系型数据库、Redis、消息队列、搜索/NoSQL 与网关信号；任意新技术栈均可通过 `--signal-profile` 外部 JSON 零代码编译扩展。

## 数据与信任边界

- 所有离线命令（`demo`、`observe`、`plan`、`merge`、`diagnose`、`report`、`compare`、`mcp`）绝不发起远程发压或修改集群状态。
- 在线采集（`collect`、`traces`、`profile`）严格只读，不调业务接口、不修改集群资源配置。
- `headers_from_env` 引用的 `LC_*` 凭据仅存于内存，绝不落盘到计划、指标或报告中。

## 核心设计取舍

| 设计决策 | 理由 |
| --- | --- |
| **无状态 CLI 与独立输出目录** | 本地开发者、CI 与 Agent 均无需部署常驻服务或专用数据库即可获得一致证据；分片归并与跨运行对比均显式消费离线产物。 |
| **L0–L3 分级能力与显式门禁** | 观测授权绝不包含发压或写入；L2/L3 强制六域隔离、发压前误路由/晚到回调探针、排空与残留归零核验，而不依赖单一布尔开关。 |
| **纯 Rust 单二进制 + 内置原生异步发压引擎** | 彻底移除 Python、外部 `k6` 与 C OpenSSL 构筑/运行时依赖（统一 `rustls` + `quinn`/`h3` + `hyper`），同时把微秒级 TCP/QUIC/TLS/HTTP2/HTTP3/gRPC 拆解、确定性平滑加权调度、实时停测守卫、HDR 直方图与 L2/L3 异步生命周期治理完全统一在一个进程内。 |

## 坚持不做的边界（产品红线）

为保持 LoadCompass 锐利、可信且零运维负担，明确不引入以下方向：

1. **不做常驻控制面或自建时序数据库**：坚持无状态单文件 CLI，复用既有监控与追踪后端，产出独立可归档的离线证据。
2. **不引入任意编程语言脚本引擎**：坚持可离线审查的声明式 JSON 规格；超复杂动态脚本与非标准协议场景留给 `k6`、`Locust` 等脚本型工具。
3. **不输出失真容量承诺**：宁可严格返回 `inconclusive` 或 `invalid_measurement`，也绝不拿模拟依赖、发压机触顶或未核验终态的 `202 Accepted` 外推生产容量。
