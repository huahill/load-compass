# LoadCompass · 负载罗盘

[English](README.md) | **简体中文**

[![变更日志](https://img.shields.io/badge/Keep_a_Changelog-2.0.0-E05735)](CHANGELOG.md)
[![Rust 1.80+](https://img.shields.io/badge/rust-1.80%2B-orange.svg)](#兼容范围)
[![单文件原生二进制](https://img.shields.io/badge/runtime%20deps-0%20(native%20engine)-brightgreen.svg)](#兼容范围)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

> **面向 Kubernetes 服务的轻量级、无状态性能观测、分层瓶颈定位与容量验证 CLI —— 纯 Rust 单文件原生二进制，内置异步发压引擎，零外部运行时依赖。**

---

## 这是什么？

LoadCompass（命令 `lc` / `loadcompass`）是一款以**可复核证据**为核心的纯 Rust 原生性能基线与分层压测工具（基于 `tokio` + `hyper` + `native-tls`），**无需 Python、无需外部 `k6`、零外部运行时依赖**，帮助研发和平台团队用实测数据而非拍脑袋回答三个关键问题：

1. **高峰时资源花在哪里？**（L0 只读资源基线与接口流量占比观测）
2. **负载增长后哪个环节先扛不住 —— 该扩 Pod 还是改代码/优化下游？**（L1–L3 分层原生发压、六层排障与全链路逐跳定位）
3. **优化之后，在相同条件下是否真的变好了？**（L1.5 六维可比性前置门禁与跨运行回归对比）

LoadCompass 生成的所有 HTML 报告均为**单文件离线文档**（零 JavaScript、零外部字体与 CDN、严格 CSP），输出语言默认自动跟随操作系统/终端区域设置（中文环境输出中文，英文及其它环境输出英文），也可随时通过 `--lang en|zh` 或 `LC_LANG=en|zh` 显式覆盖，可直接发给团队评审或长期归档。

---

## 解决什么痛点？

| 真实工程痛点 | LoadCompass 的解法 |
| --- | --- |
| **接口变慢就盲目扩 Pod** —— 不知道瓶颈究竟在容器 CPU、CFS 限流、宿主机邻居、JVM GC、数据库连接池还是外部慢 RPC。 | **六层排障排除法**自动核验发压机、网络/TLS、响应传输、Pod 资源与 CFS 限流、宿主机 CPU、应用运行时与下游依赖，在报告顶部直接标出核心瓶颈与“要不要扩容”结论。 |
| **被“HTTP 200 / 202”假象误导** —— 压测机并发触顶暗中降速、业务字段返回错误、或异步接口秒回 `202` 但后台任务全挂。 | **四层流量口径**（计划 / 实际到达 / HTTP / 请求与迭代级业务成功）+ **受理与终态完成双口径** + 自动检出失真反例（`CONCURRENCY_CAPPED`、`HTTP_OK_BUSINESS_FAILED`、`SUBMIT_OK_TERMINAL_FAILED`）。 |
| **优化前后各说各话、没法回归对比** —— 副本数、数据规模、采样步长或模拟依赖变了却直接拿两次延迟比大小。 | **六维可比性前置门禁**自动校验场景负载、版本、配额副本、数据规模、采样口径、依赖与链路拓扑，条件不可比时拒绝给出误导性回归结论。 |
| **不敢压写接口和跨服务异步链路** —— 怕污染共享库、泄露鉴权 Token、或压完留下成千上万孤儿任务。 | **强安全护栏**：`LC_*` 运行时环境变量鉴权（零凭据落盘）、默认仅本机回环、非生产远程显式授权门禁、L2/L3 发压前防误路由与晚到回调探针、停压排空、自动清理与残留归零核验。 |

---

## 核心能力全景（L0 → L3）

| 阶段 | 聚焦问题 | 核心能力 |
| --- | --- | --- |
| **L0 · 观测** | 现有负载资源基线 | 离线合成演示与导出分析（`demo`、`observe`）；授权只读采集 K8s 快照与 Prometheus 历史（`collect`），自动采集历史限额、CFS 限流、Pod 丢包、匿名化宿主机 CPU、JVM/HikariCP 信号，以及**多标准只读 HTTP 接口流量占比**（OpenTelemetry / Micrometer / 通用 Prometheus）。 |
| **L1 · 只读压测** | 查询容量与六层诊断 | 离线安全审查（`plan`）、`LC_*` 运行时认证头（零凭据落盘）、确定性平滑加权多接口混合流量、内置原生 Rust 异步发压引擎（`run`，默认开启 HTTP/1.1 Keep-Alive 连接池与 W3C `traceparent` 链路头自动注入及慢请求 `trace_id` 采集，支持 `--no-keepalive` / `--no-trace-w3c`、`--param KEY=VALUE` 脱敏实验参数快照、微秒级阶段计时与实时自动熔断）、只读拉取 Tempo / Jaeger / Zipkin 分布式链路（`traces`）、六层排障 + 慢 SQL / 下游 RPC 逐 Span 与 N+1 定位 + 五大通用机制与参数调优杠杆（`diagnose --traces`）、零 JS 视觉焦点报告（`report`）及带调参变更对照的六维可比性回归对比（`compare`）。 |
| **L2 · 隔离写入** | 写入与异步任务排空 | 显式 `level: "L2"` 六域隔离门禁（凭据/数据库/缓存/队列/定时任务/外部调用）、声明式请求体模板与响应提取、异步轮询与超时取消、发压前防误路由探针、`--max-terminal-failure-rate` 自动停测、优雅排空、自动清理与残留归零核验。 |
| **L3 · 全链路** | 多服务协同逐跳定位 | 显式 `level: "L3"` 多服务拓扑门禁（要求 ≥2 个真实隔离服务，阻断共享/未知服务）、逐迭代 `X-LoadCompass-Trace` 关联头传播、发压前晚到回调探针、排空后逐跳追踪采集、端到端多色堆叠瓶颈定位（`CHAIN_HOP_BOTTLENECK`）及模拟边界/环境差异披露。 |

---

## 快速上手与使用方式

### 1. 安装

提供 **Linux（`x86_64`、`arm64`）**、**macOS（`arm64`、`x86_64`）** 与 **Windows（`x86_64`）** 五平台单文件原生裸二进制，以及官方多架构容器镜像（`ghcr.io/huahill/load-compass`），下载即用、零运行时依赖。

```sh
# 方式 A：从 GitHub Releases 直接下载对应平台裸二进制
# macOS / Linux：
chmod +x lc-<os>-<arch>
mv lc-<os>-<arch> /usr/local/bin/lc
lc --help

# Windows（PowerShell）：
.\lc-windows-x86_64.exe --help

# 方式 B：通过 cargo-binstall 快速安装或使用 Cargo 从源码安装（Rust 1.80+）
cargo binstall load-compass
# 或：cargo install --path .

# 方式 C：使用官方多架构容器镜像（linux/amd64 与 linux/arm64）
docker run --rm ghcr.io/huahill/load-compass:latest --help
```

### 2. 30 秒零配置只读快测（`lc quick`）

如果想先对本机或授权非生产测试环境的单个接口做一次快速压测、不想一开始就手写 `spec.json`，直接使用 `lc quick`：严格限定只读 `GET`/`HEAD`、内置错误率/停滞守卫与终端实时进度，并产出标准 `plan.json`、`execution.json` 和 `metrics.json`：

```sh
out=$(mktemp -d)

# 1) 本机服务快测（默认校验 HTTP 200 + 响应体非空；可追加 JSON 结构或子串业务断言）
lc quick \
  --url http://127.0.0.1:8080/api/items?page=1 \
  --rate 20 \
  --duration 10 \
  --expect-json-path '$.items' \
  --expect-json-type array \
  --out "$out/quick"

# 2) 授权非生产远程服务快测 + LC_* 运行时鉴权头（零密钥落盘）
export LC_AUTH_TOKEN="Bearer <ephemeral-token>"
lc quick \
  --url https://staging-api.example.internal/api/items \
  --allow-remote-host staging-api.example.internal \
  --environment staging \
  --header-from-env Authorization=LC_AUTH_TOKEN \
  --expect-contains '"items"' \
  --rate 20 \
  --duration 15 \
  --out "$out/quick-remote"

# 3) 测完直接衔接离线诊断与零 JS HTML 报告
lc diagnose --execution "$out/quick/execution.json" --out "$out/diag"
lc report --diagnosis "$out/diag/diagnosis.json" --metrics "$out/quick/metrics.json" --out "$out/report"
```

> 在 CI 脚本中可传入 `-q` / `--quiet` 关闭终端实时进度刷新。如需多接口加权混合、带宿主机/Pod 反压护栏的阶梯摸顶（`lc discover`）或 L2/L3 写入与全链路验证，再平滑过渡到 `lc plan` → `lc run`。

### 3. 离线演示与合成报告体验（零网络请求）

```sh
out=$(mktemp -d)
lc demo --out "$out/demo"
echo "在浏览器打开：$out/demo/report.html"
```

使用仓库自带合成样例体验完整的 L1.4 诊断与 L1.5 零 JS 离线报告：

```sh
out=$(mktemp -d)
lc diagnose \
  --execution examples/l1.4-synthetic/execution.json \
  --service examples/l1.4-synthetic/service-summary.json \
  --dependencies examples/l1.4-synthetic/dependencies.json \
  --criteria examples/l1.4-synthetic/criteria.json \
  --out "$out/diag"

lc report \
  --diagnosis "$out/diag/diagnosis.json" \
  --metrics examples/l1.4-synthetic/metrics.json \
  --out "$out/report"
```

### 4. L0 · 授权集群只读观测

采集短窗口 Prometheus 历史、容器 CFS 限流、宿主机 CPU、运行时指标与只读接口流量占比（需可信 kubeconfig 与 `kubectl`）：

```sh
out=$(mktemp -d)
lc collect \
  --kubeconfig /path/to/nonprod.kubeconfig \
  --environment staging \
  --namespace app-ns \
  --deployment my-service \
  --container my-service \
  --prom-namespace monitoring \
  --minutes 30 \
  --step-seconds 15 \
  --out "$out/l0"
```

### 5. L1 · 受控只读压测、瓶颈诊断与回归对比

可直接从多接口加权混合标准模板 [examples/l1-weighted-mix.example.json](examples/l1-weighted-mix.example.json)（或单接口示例 [examples/l1.1-plan.example.json](examples/l1.1-plan.example.json)）起步：

```sh
out=$(mktemp -d)

# 1）离线安全审查（规划阶段零网络请求）
lc plan --spec examples/l1-weighted-mix.example.json --out "$out/plan"

# 2）先用 --dry-run 校验执行配置（零请求；鉴权仅通过 LC_* 环境变量注入，绝不落盘）
export LC_AUTH_TOKEN="Bearer your-nonprod-token"
lc run --plan "$out/plan/plan.json" --scenario readonly-weighted-mix \
  --base-url http://127.0.0.1:8080 --dry-run --out "$out/dry"

# 3）使用内置 Rust 异步引擎执行受控压测（非生产远程目标须显式传 --allow-remote-host 并开启停测保护）
lc run --plan "$out/plan/plan.json" --scenario readonly-weighted-mix \
  --base-url https://staging.example.test \
  --allow-remote-host staging.example.test \
  --max-error-rate 0.05 --max-stale-seconds 10 --max-p95-latency-ms 1000 \
  --out "$out/run"

# 4）可选：从 Grafana Tempo / Jaeger / Zipkin 只读拉取慢请求链路 Span（支持 K8s API Service Proxy 或 --backend-url）
lc traces --execution "$out/run/execution.json" \
  --kubeconfig /path/to/nonprod.kubeconfig \
  --trace-namespace monitoring --trace-service tempo \
  --out "$out/traces"

# 5）纯离线诊断与单文件 HTML 报告（传入 --traces 可直接定位慢 SQL、下游 RPC 热点与疑似 N+1 循环）
lc diagnose --execution "$out/run/execution.json" --service "$out/l0/summary.json" \
  --traces "$out/traces/traces.json" --out "$out/diag"
lc report --diagnosis "$out/diag/diagnosis.json" --metrics "$out/run/metrics.json" --out "$out/report"

# 6）优化前后六维可比性回归对比
lc compare \
  --baseline "$out/baseline/diagnosis.json" \
  --candidate "$out/candidate/diagnosis.json" \
  --baseline-meta "$out/baseline-meta.json" \
  --candidate-meta "$out/candidate-meta.json" \
  --out "$out/compare"
```

### 6. L2 隔离写入与 L3 多服务全链路

离线审查仓库自带的 L2 与 L3 合成计划，或直接套用可跨项目复用的 K8s L2 隔离沙箱套件（[examples/k8s-l2-sandbox/README.zh-CN.md](examples/k8s-l2-sandbox/README.zh-CN.md)，含共享 WireMock、零代码 Nginx 防误路由与清理 Sidecar）：

```sh
out=$(mktemp -d)
lc plan --spec examples/l2-write-plan.example.json --out "$out/plan-l2"
lc plan --spec examples/l3-chain-plan.example.json --out "$out/plan-l3"
```

完整 JSON 字段说明（`headers_from_env`、`selection: "weighted"`、L2 `isolation`/`poll`、L3 `chain`/`trace_query`）与退出码定义见 [完整使用指南](docs/zh-CN/guide.md)。

---

## AI / Agent 集成（Agent Skills）

LoadCompass 天生面向 **AI Coding Agent / 运维 Agent** 友好：所有命令无状态且零外部运行时依赖，统一输出稳定 Schema 的结构化 JSON（`summary.json`、`plan.json`、`diagnosis.json`、`comparison.json`）与零 JS 单文件 HTML 报告，配合语义化退出码（`0` 通过、`2` 参数无效、`3` 阻断/未达标/不可比、`4` 执行失败、`5` 守卫停测）和强安全护栏（防误打生产、凭据不落盘、L2/L3 强隔离），让 Agent 可以安全自主完成性能观测、瓶颈排障与回归验证。

仓库内置了开箱即用的 **Agent Skills**（主技能 [skills/load-compass/SKILL.md](skills/load-compass/SKILL.md) 与短入口 [skills/lc/SKILL.md](skills/lc/SKILL.md)），适配 **Claude Code**、**Codex**、**Antigravity**、**Cursor** 等支持 Agent Skills 规范的工具：

```sh
# 1）确保 `lc` 已加入 PATH（从 GitHub Releases 下载裸二进制，或执行 `cargo install --path .`）
lc --version

# 2）通过 Agent Skills CLI 一键安装
npx skills add huahill/LoadCompass

# 或者克隆仓库后手动软链到你的 Agent 技能目录（如 ~/.agents/skills 或 ~/.claude/skills）
git clone https://github.com/huahill/LoadCompass.git
ln -s "$PWD/LoadCompass/skills/load-compass" ~/.agents/skills/load-compass
ln -s "$PWD/LoadCompass/skills/lc" ~/.agents/skills/lc
```

安装完成后，可以直接在对话里向 AI Agent 下达任务：
- “用 `$lc` 生成一份离线演示基线并帮我解读报告。”
- “用 `$lc` 结合 `<kubeconfig>` 只读采集 `<namespace>` 下 `<deployment>` 最近 30 分钟的 L0 资源基线和只读接口流量占比。”
- “用 `$lc` 离线审查这份 L1/L2 压测计划，在授权测试环境按停测守卫跑一轮，并诊断到底是哪一层先出现瓶颈。”

---

## 兼容范围

| 能力 | 必需环境 | 可选工具 |
| --- | --- | --- |
| `demo`、`observe`、`plan`、`run`、`diagnose`、`report`、`compare` | 单文件 `lc` 二进制（Linux / macOS / Windows） | 无（内置原生 Rust 异步发压引擎） |
| `collect`、`traces`（K8s / Prometheus / Tempo / Jaeger / Zipkin 只读采集） | 单文件 `lc` 二进制与授权 kubeconfig（或 `--backend-url`） | `kubectl`（经 K8s API Proxy 查询时） |

---

## 文档导航

- [完整使用指南](docs/zh-CN/guide.md)
- [总体架构与设计取舍](docs/zh-CN/architecture.md)
- [分级路线图与结论边界](docs/zh-CN/roadmap.md)
- [变更记录](CHANGELOG.md) · [安全策略](SECURITY.md) · [贡献指南](CONTRIBUTING.md)

## 开源许可证

本项目基于 [Apache License 2.0](LICENSE) 开源。
