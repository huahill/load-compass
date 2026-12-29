# LoadCompass 总体架构

[English](../en/architecture.md) | **简体中文**

## 核心链路

```mermaid
flowchart LR
    A["CLI (lc / loadcompass)"] --> B["L0: demo / observe / collect"]
    A --> C["L1-L3: plan（离线安全审查）"]
    C --> D["L1-L3: run（内置 Rust 异步引擎 + 停测 + W3C traceparent）"]
    D --> T["traces（只读 Tempo / Jaeger / Zipkin 链路 Span 聚合）"]
    B --> E["diagnose（离线六层排障 + Span + L2/L3 归因）"]
    D --> E
    T --> E
    E --> F["report（零 JS 单文件离线 HTML）"]
    E --> G["compare（六维可比性回归门禁）"]
```

## 模块职责

| 职责 | 实现入口 | 关键不变量 |
| --- | --- | --- |
| 命令行与编排 | `src/cli.rs`、`src/main.rs`、`src/bin/loadcompass.rs` | 无状态 CLI、仅写新目录（`0o700`）、统一退出码、单文件原生二进制 |
| L0 解析与校验 | `src/observations.rs` | 脱敏输入、K8s 单位换算、缺测保留不补零 |
| L0 在线只读采集 | `src/cluster.rs`、`src/prometheus.rs` | 仅限授权只读查询、多标准 HTTP 指标自动适配与后端诊断增强 |
| L1–L3 计划审查 | `src/planning.rs` | 零网络零子进程、仅允许 `LC_*` 运行时认证头、L2/L3 隔离与拓扑门禁 |
| 原生发压引擎与守卫 | `src/engine.rs` | 内置 `tokio` + `hyper` + `native-tls` 恒定到达率引擎、Keep-Alive 连接池、W3C `traceparent` 自动注入与慢请求 `trace_id` 采集、微秒级阶段计时、实时停测守卫、防误路由与晚到回调探针、排空与残留归零核验 |
| 分布式链路 Span 聚合 | `src/tracing.rs` | 只读经 K8s API Service Proxy 或直连 URL 拉取 Tempo（OTLP JSON）/ Jaeger / Zipkin v2 链路，脱敏聚合慢 SQL 与下游 RPC Span 并检出 `N+1` 循环 |
| 离线性能诊断 | `src/diagnosis.rs` | 四层流量口径、六层排障排除矩阵、内部 Span 热点归因（`TRACE_SPAN_BOTTLENECK`）、六大通用机制调优杠杆（`tuning_recommendations`，含异步队列公平性 / 饥饿检测）、脱敏 `--param` 实验参数快照、L2 受理/终态双口径、L3 逐跳瓶颈定位 |
| 报告、回归与国际化 | `src/report.rs`、`templates/*.html`、`templates/report.css`、`src/regression.rs`、`src/i18n.rs` | 编译期 Askama 模板直接内嵌于单二进制中，零 JS 严格 CSP 单文件 HTML、默认自动转义、六维可比性前置门禁、`parameter_changes` 调参变更对照、集中式 `--lang en\|zh` 双语渲染 |

## 多语言与观测标准适配原则

- **第 1～5 层完全与语言和框架无关**：发压机余量、客户端阶段耗时拆解、K8s 容器 CPU/内存/CFS 限流/网络丢包/重启、以及宿主机节点 CPU 直接适用于 Java、Go、Node.js、Python、Rust、.NET 等任意 HTTP 服务。
- **第 6 层 HTTP 指标按标准优先级自动探测**：`src/prometheus.rs` 依次匹配 OpenTelemetry 语义约定（`http_server_request_duration_seconds_*`）→ Micrometer（`http_server_requests_seconds_*`）→ 通用 Prometheus HTTP 指标（`http_request_duration_seconds_*` / `http_requests_total`）。
- **语言运行时画像按实测需求演进**：目前已内置 JVM / HikariCP 画像；后续接入 Go、Node.js、Python 真实待测服务时按能力探测扩展并归一化为统一诊断信号。

## 数据与信任边界

- 所有离线命令（`demo`、`observe`、`plan`、`diagnose`、`report`、`compare`）零网络调用、零子进程。
- 在线采集（`collect` 与 `traces`）严格只读，不调业务接口、不修改集群资源配置。
- `headers_from_env` 引用的 `LC_*` 凭据仅存于内存，绝不落盘到计划、指标或报告中。

## 核心设计取舍

| 设计决策 | 理由 |
| --- | --- |
| **无状态 CLI 与独立输出目录** | 本地开发者、CI 与 Agent 均无需部署常驻服务或专用数据库即可获得一致证据；跨运行对比显式传入历史产物。 |
| **L0–L3 分级能力与显式门禁** | 观测授权绝不包含发压或写入；L2/L3 强制六域隔离、发压前误路由/晚到回调探针、排空与残留归零核验，而不依赖单一布尔开关。 |
| **纯 Rust 单二进制 + 内置原生异步发压引擎** | 彻底移除 Python、外部 `k6` 与系统 OpenSSL 依赖，同时把微秒级 TCP/TLS/TTFB/传输拆解、确定性平滑加权调度、实时停测守卫与 L2/L3 异步生命周期治理完全统一在一个进程内。 |
