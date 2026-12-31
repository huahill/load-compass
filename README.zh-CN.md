# LoadCompass · 负载罗盘

[English](README.md) | **简体中文**

[![变更日志](https://img.shields.io/badge/Keep_a_Changelog-2.0.0-E05735)](CHANGELOG.md)
[![Rust 1.80+](https://img.shields.io/badge/rust-1.80%2B-orange.svg)](#兼容范围)
[![单文件原生二进制](https://img.shields.io/badge/runtime%20deps-0%20(native%20engine)-brightgreen.svg)](#兼容范围)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

> **面向裸机、虚拟机、Docker 与 Kubernetes 服务的无状态 Rust 压测与六层瓶颈定位 CLI —— 纯单文件原生二进制，内置 HTTP/1.1 · HTTP/2 · HTTP/3 · gRPC · SSE · WebSocket 异步发压引擎、自动稳态预热、无状态分片归并与 MCP 集成，零外部运行时依赖。**

---

## 这是什么？

LoadCompass（命令 `lc` / `loadcompass`）是一款以**可复核证据**为核心、**环境无关**的纯 Rust 原生性能基线与分层压测工具（基于 `tokio` + `hyper` + `quinn`/`h3` + `rustls`），在 **裸机 Linux、虚拟机、Docker / Compose 与 Kubernetes** 上行为完全一致，**无需 Python、无需外部 `k6`、零 OpenSSL、零外部运行时依赖**，帮助研发和平台团队用实测数据而非拍脑袋回答三个关键问题：

1. **高峰时资源花在哪里？**（L0 只读观测：应用运行时、数据库、缓存、消息队列、网关与接口流量占比）
2. **负载增长后哪个环节先扛不住 —— 该扩容还是改代码/优化下游？**（L1–L3 原生 HTTP/1.1 · HTTP/2 · HTTP/3 · gRPC · SSE · WebSocket 发压、自动稳态预热、带反压护栏的阶梯摸顶、无状态分片归并与六层排障）
3. **优化之后在相同条件下是否真的变好了？扩容副本是否线性扩展？**（六维可比性回归门禁、`1 → 2 → N` 多副本扩展线性度审计、CI 模板与内置 MCP Server）

LoadCompass 生成的所有 HTML 报告均为**单文件离线文档**（零 JavaScript、零外部字体与 CDN、严格 CSP），输出语言默认自动跟随操作系统/终端区域设置（中文环境输出中文，英文及其它环境输出英文），也可随时通过 `--lang en|zh` 或 `LC_LANG=en|zh` 显式覆盖，可直接发给团队评审或长期归档。

---

## 解决什么痛点？

| 真实工程痛点 | LoadCompass 的解法 |
| --- | --- |
| **接口变慢就盲目加机器/扩 Pod** —— 不知道瓶颈究竟在容器/宿主机 CPU、CFS 限流、GC/Event Loop、数据库/Redis/MQ 还是外部慢 RPC。 | **六层排障排除法**自动核验发压机、网络/TLS、响应传输、容器/宿主机资源、多语言运行时（JVM / Go / Node.js / Python / Rust / .NET）、数据库/缓存/MQ/网关引擎、分布式链路 Span 与 CPU 热点函数，一屏标出主瓶颈与“要不要扩容”结论。 |
| **被“HTTP 200 / 202”假象误导** —— 压测机并发触顶暗中降速、业务字段返回错误、或异步接口秒回 `202` 但后台任务积压或饥饿超时。 | **四层流量口径**（计划 / 实际到达 / HTTP / 请求与迭代级业务成功）+ **受理与终态完成双口径** + **异步队列饥饿检测** + 自动检出失真反例（`CONCURRENCY_CAPPED`、`HTTP_OK_BUSINESS_FAILED`、`SUBMIT_OK_TERMINAL_FAILED`）。 |
| **优化前后与多副本扩容各说各话** —— 副本数、数据规模、采样步长或模拟依赖变了却直接拿延迟比大小。 | **六维可比性前置门禁**（`lc compare`）校验场景负载、版本、配额副本、数据规模、采样口径、依赖与链路拓扑；提供 **`--mode scaling`** 量化 `1 → 2 → N` 扩展效率并检出多副本并发争用。 |
| **不敢压写接口和跨服务异步链路** —— 怕污染共享库、泄露鉴权 Token、或压完留下成千上万孤儿任务。 | **强安全护栏**：`LC_*` 运行时环境变量鉴权（零凭据落盘）、默认仅本机回环、非生产远程显式授权门禁、L2/L3 发压前防误路由与晚到回调探针、停压排空、自动清理与残留归零核验。 |

---

## 核心能力全景（L0 → L3）

| 阶段 / 模块 | 聚焦问题 | 核心能力 |
| --- | --- | --- |
| **L0 · 观测** | 全栈资源基线 | 离线合成演示与导出分析（`demo`、`observe`）；只读 Prometheus 与可选 K8s 采集（`collect`），内置 MySQL/PostgreSQL、Redis、Kafka/RabbitMQ/RocketMQ、Elasticsearch/OpenSearch、MongoDB、Memcached、NGINX Ingress、Envoy 与多语言运行时（JVM / Go / Node.js / Python / Rust / .NET），支持外部声明式 `--signal-profile` JSON 零代码扩展及多标准 HTTP 流量占比（OpenTelemetry / Micrometer / Prometheus）。 |
| **L1 · 只读压测** | 查询容量、摸顶与诊断 | 30 秒零配置快测（`quick`）、离线安全审查（`plan`）、原生异步引擎（`run`，支持 **HTTP/1.1 Keep-Alive、HTTP/2 多路复用、HTTP/3 (QUIC)、零 `protoc` gRPC 一元调用、SSE 流式（含 TTFT）与 WebSocket（`ws://`/`wss://`）**、全链路纯 Rust `rustls`、`--ca-cert`、自动稳态预热 `--warmup`、平滑加权混合与 W3C `traceparent`）、**带宿主机/Pod 实时反压护栏的阶梯摸顶（`discover`）**、**无状态分片发压与离线 HDR 归并（`run --shard i/N` + `merge`）**、Tempo/Jaeger/Zipkin Span 定位（`traces`）、Pyroscope/`pprof`/折叠栈热点（`profile`）、六层诊断（`diagnose`）、零 JS HTML 报告（`report`）及回归/扩展审计（`compare --mode regression\|scaling`）。 |
| **L2 · 隔离写入** | 写入、混合与生命周期 | 显式 `level: "L2"` 六域隔离门禁、读写混合并发（`workloads`）、有状态多阶段串联（`phases`：`CREATE -> STOP -> DELETE` 及 `export_pool`/`from_pool`）、防误路由探针、异步终态轮询与队列公平性检测、`--max-terminal-failure-rate` 自动停测、优雅排空、自动清理与残留归零核验。 |
| **L3 · 全链路** | 多服务协同与影子路由 | 显式 `level: "L3"` 多服务拓扑门禁（≥2 个真实隔离服务）、`X-LoadCompass-Trace` 关联、晚到回调拦截探针、渐进式去 Mock 与影子流量手册、主瓶颈跳定位（`CHAIN_HOP_BOTTLENECK`）及跨服务超时/背压重试风暴归因（`CHAIN_RETRY_STORM`）。 |
| **CI 与 AI Agent** | 自动化闭环 | 内置严格只读/离线的 **stdio JSON-RPC 2.0 MCP Server（`lc mcp`）**、开箱即用 GitHub Actions / GitLab CI 回归门禁模板（`examples/ci/`）及内置 Agent Skills（`skills/load-compass/`）。 |

---

## 快速上手与使用方式

### 1. 安装

提供 **Linux（`x86_64`、`arm64`）**、**macOS（`arm64`、`x86_64`）** 与 **Windows（`x86_64`）** 五平台标准压缩归档，以及官方多架构容器镜像（`ghcr.io/huahill/load-compass`），解压即用、零运行时依赖。

```sh
# 方式 A：从 GitHub Releases 下载并解压对应平台归档
# macOS / Linux：
tar -xzf lc-<os>-<arch>.tar.gz
mv lc /usr/local/bin/lc
lc --help

# Windows（PowerShell）：
Expand-Archive lc-windows-x86_64.zip -DestinationPath .\lc
.\lc\lc.exe --help

# 方式 B：通过 cargo-binstall 快速安装或使用 Cargo 从源码安装（Rust 1.80+）
cargo binstall load-compass
# 或：cargo install --path .

# 方式 C：使用官方多架构容器镜像（linux/amd64 与 linux/arm64）
docker run --rm ghcr.io/huahill/load-compass:latest --help
```

### 2. 一行命令零配置快测（`lc quick`）

无需手写 `spec.json`，也无需先建输出目录，一行命令即可对本机接口（物理机、虚拟机、Docker 或 K8s 均可）发起受护栏保护的只读压测，并在终端直接输出结构化结果卡片：

```sh
# 1）最快 1 行直接测（默认 10 req/s × 10s，零配置文件、零文件落盘）
lc quick http://127.0.0.1:8080/health

# 2）按需调整速率 / 时长 / 自动预热 / 协议（http1|http2|http3|sse|websocket）与业务断言
lc quick http://127.0.0.1:8080/api/items?page=1 -r 20 -d 10 --warmup \
  --expect-json-path '$.items' --expect-json-type array
```

```text
LoadCompass 快速探测 · 通过  [HTTP/1.1]
────────────────────────────────────────────────────────────────
  目标        GET http://127.0.0.1:8080/health
  吞吐        100 次请求 · 耗时 10.0s · 10.0 req/s · 并发峰值 1
  结果        业务通过 100.0% (100/100) · HTTP 失败 0.00% (0)
  延迟        P50 1.8ms · P95 4.2ms · P99 5.1ms · 最大 6.3ms
  阶段 P95    建连 0.4ms · TLS 0.0ms · 等待(TTFB) 3.6ms · 接收 0.2ms
────────────────────────────────────────────────────────────────
```

需要探测授权的非生产远程服务，或把产物落盘衔接离线诊断与 HTML 报告时，加上 `--allow-remote-host <主机名>` 和 `-o <目录>`：

```sh
out=$(mktemp -d)
export LC_AUTH_TOKEN="Bearer <ephemeral-token>"

lc quick https://staging-api.example.internal/api/items \
  --allow-remote-host staging-api.example.internal \
  --environment staging \
  --header-from-env Authorization=LC_AUTH_TOKEN \
  -r 20 -d 15 -o "$out/quick"

lc diagnose --execution "$out/quick/execution.json" --out "$out/diag"
lc report --diagnosis "$out/diag/diagnosis.json" --metrics "$out/quick/metrics.json" --out "$out/report"
```

> 同时支持位置参数 `<URL>` 与 `--url <URL>`。可按需传入 `-p http1|http2|http3|sse|websocket`、`--warmup`（自动收敛稳态预热）、`--ca-cert <PEM>`（信任非生产内部 CA，绝不跳过校验）或 `-q` / `--quiet`（脚本静默模式）。如需 gRPC、`POST` SSE 流式压测、加权混合、分片发压或 L2/L3 写入验证，可平滑过渡到 `lc plan` → `lc run` / `lc discover`。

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

### 4. 阶梯摸顶、无状态分片发压与多副本扩展审计

```sh
out=$(mktemp -d)

# 离线审查 HTTP/1.1、HTTP/2、HTTP/3 或 gRPC 计划
lc plan --spec examples/l1-weighted-mix.example.json --out "$out/plan"

# 带宿主机 CPU 实时反压护栏的阶梯摸顶（直连 --telemetry-url 或 --kubeconfig 均可）
lc discover --plan "$out/plan/plan.json" --scenario readonly-weighted-mix \
  --base-url http://127.0.0.1:8080 --rates 25,50,100,150 \
  --telemetry-url http://127.0.0.1:9090 --max-host-cpu-ratio 0.80 \
  --out "$out/discover"

# 无状态水平分片发压（裸机/虚拟机、Docker Compose、K8s Indexed Job 通用）+ 离线 HDR 直方图归并
for i in 1 2 3; do
  lc run --plan "$out/plan/plan.json" --scenario readonly-weighted-mix \
    --base-url http://127.0.0.1:8080 --shard "${i}/3" --run-group "scale-1" \
    --out "$out/shard-${i}" &
done
wait
lc merge --input "$out/shard-1" --input "$out/shard-2" --input "$out/shard-3" --out "$out/merged"

# 性能回归对比或 1 -> 2 -> N 多副本扩展线性度审计
lc compare --mode scaling \
  --baseline "$out/diag-1rep/diagnosis.json" \
  --candidate "$out/diag-2rep/diagnosis.json" \
  --out "$out/scaling"
```

### 5. L2 隔离写入、L3 影子流量与开箱即用 CI 门禁

- **L2 / L3 计划与渐进式去 Mock**：参考 [examples/l2-write-plan.example.json](examples/l2-write-plan.example.json)、[examples/l3-chain-plan.example.json](examples/l3-chain-plan.example.json)、渐进式去 Mock 与影子流量套件（[examples/l3-progressive-democking/README.zh-CN.md](examples/l3-progressive-democking/README.zh-CN.md)）及 K8s L2 隔离沙箱套件（[examples/k8s-l2-sandbox/README.zh-CN.md](examples/k8s-l2-sandbox/README.zh-CN.md)）。
- **开箱即用 CI/CD 回归门禁**：直接复用 [examples/ci/github-actions-regression.yml](examples/ci/github-actions-regression.yml) 或 [examples/ci/gitlab-ci-regression.yml](examples/ci/gitlab-ci-regression.yml)，自动在 PR / MR 评论 `comparison.md` 并在性能退化时非零阻断（退出码 `3`）。

全部子命令（`collect`、`traces`、`profile`、`merge`、`mcp`）、自定义 `--signal-profile` JSON 与退出码规范见 [完整使用指南](docs/zh-CN/guide.md)。

---

## AI / Agent 集成（MCP Server 与 Agent Skills）

LoadCompass 原生面向 **AI Coding Agent / 运维 Agent** 设计：

- **内置 Stdio MCP Server（`lc mcp`）**：通过标准 JSON-RPC 2.0 stdio 暴露严格只读/离线的分析工具（`lc_demo`、`lc_observe`、`lc_plan`、`lc_diagnose`、`lc_report`、`lc_compare`、`lc_profile`），刻意不暴露远程发压（`run`/`discover`）与集群变更：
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
- **内置 Agent Skills**：主技能 [skills/load-compass/SKILL.md](skills/load-compass/SKILL.md) 与短入口 [skills/lc/SKILL.md](skills/lc/SKILL.md)，适配 **Claude Code**、**Codex**、**Antigravity**、**Cursor** 等工具：
  ```sh
  npx skills add huahill/load-compass
  ```

---

## 兼容范围

| 能力 | 必需环境 | 可选工具 |
| --- | --- | --- |
| `demo`、`observe`、`plan`、`quick`、`run`、`merge`、`discover`、`diagnose`、`report`、`compare`、`mcp` | 单文件 `lc` 二进制（Linux / macOS / Windows） | 无（裸机、虚拟机、Docker 或 Kubernetes 均可运行） |
| `collect`、`traces`、`profile`（Prometheus / Tempo / Jaeger / Zipkin / Pyroscope 只读采集） | 单文件 `lc` 二进制 + 直连 `--backend-url` / `--telemetry-url` 或授权 `--kubeconfig` | `kubectl`（仅经 K8s API Proxy 查询时需要） |

---

## 文档导航

- [完整使用指南](docs/zh-CN/guide.md)
- [总体架构、分级边界与产品红线](docs/zh-CN/architecture.md)
- [变更记录](CHANGELOG.md) · [安全策略](SECURITY.md) · [贡献指南](CONTRIBUTING.md)

## 开源许可证

本项目基于 [Apache License 2.0](LICENSE) 开源。
