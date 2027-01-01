//! Bilingual (English default / Simplified Chinese) localization tables for
//! LoadCompass reports, Markdown summaries, and diagnostic explanations.
//! All Chinese UI/report strings are centralized in this module so the core
//! engine and business logic remain 100% English.

use clap::ValueEnum;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum Lang {
    /// English (default)
    #[default]
    En,
    /// Simplified Chinese
    Zh,
}

impl Lang {
    pub fn html_lang(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Zh => "zh-CN",
        }
    }

    pub fn is_zh(self) -> bool {
        matches!(self, Lang::Zh)
    }

    #[inline]
    pub fn t(self, en: &'static str, zh: &'static str) -> &'static str {
        match self {
            Lang::En => en,
            Lang::Zh => zh,
        }
    }
}

/// Parse a locale tag (e.g. `zh_CN.UTF-8`, `zh-Hans-CN`, `en_US.UTF-8`, `C`, `POSIX`) into `Lang`.
///
/// Bare encodings like `UTF-8` return `None`. When `c_is_decisive` is false (used for `LANG`),
/// neutral `C`/`POSIX` values also return `None` so OS-native locale detection can still run on
/// platforms like macOS where terminals often default `LANG` to `UTF-8` or `C.UTF-8`.
pub fn parse_locale_tag(raw: &str, c_is_decisive: bool) -> Option<Lang> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if base.is_empty() || base == "utf-8" || base == "utf8" {
        return None;
    }
    if base == "zh" || base.starts_with("zh_") || base.starts_with("zh-") {
        return Some(Lang::Zh);
    }
    if base == "c" || base == "posix" {
        return if c_is_decisive { Some(Lang::En) } else { None };
    }
    Some(Lang::En)
}

fn resolve_env_lang(
    lc_lang: Option<&str>,
    lc_all: Option<&str>,
    lc_messages: Option<&str>,
    language: Option<&str>,
    lang_env: Option<&str>,
) -> Option<Lang> {
    if let Some(l) = lc_lang.and_then(|s| parse_locale_tag(s, true)) {
        return Some(l);
    }
    if let Some(l) = lc_all.and_then(|s| parse_locale_tag(s, true)) {
        return Some(l);
    }
    if let Some(l) = lc_messages.and_then(|s| parse_locale_tag(s, true)) {
        return Some(l);
    }
    if let Some(v) = language {
        for part in v.split(':') {
            if let Some(l) = parse_locale_tag(part, true) {
                return Some(l);
            }
        }
    }
    if let Some(l) = lang_env.and_then(|s| parse_locale_tag(s, false)) {
        return Some(l);
    }
    None
}

/// Pure language resolution helper for deterministic testing.
///
/// Precedence:
/// `--lang` > `LC_LANG` > `LC_ALL` > `LC_MESSAGES` > `LANGUAGE` > `LANG` > OS locale > `en`.
pub fn resolve_lang_from(
    cli_lang: Option<Lang>,
    lc_lang: Option<&str>,
    lc_all: Option<&str>,
    lc_messages: Option<&str>,
    language: Option<&str>,
    lang_env: Option<&str>,
    os_locale: Option<&str>,
) -> Lang {
    if let Some(l) = cli_lang {
        return l;
    }
    if let Some(l) = resolve_env_lang(lc_lang, lc_all, lc_messages, language, lang_env) {
        return l;
    }
    if let Some(l) = os_locale.and_then(|s| parse_locale_tag(s, true)) {
        return l;
    }
    Lang::En
}

/// Resolve output language from CLI flag, environment locale variables, and OS locale.
pub fn resolve_lang(cli_lang: Option<Lang>) -> Lang {
    if let Some(l) = cli_lang {
        return l;
    }
    let lc_lang = std::env::var("LC_LANG").ok();
    let lc_all = std::env::var("LC_ALL").ok();
    let lc_messages = std::env::var("LC_MESSAGES").ok();
    let language = std::env::var("LANGUAGE").ok();
    let lang_env = std::env::var("LANG").ok();
    if let Some(l) = resolve_env_lang(
        lc_lang.as_deref(),
        lc_all.as_deref(),
        lc_messages.as_deref(),
        language.as_deref(),
        lang_env.as_deref(),
    ) {
        return l;
    }
    if let Some(l) = sys_locale::get_locale().and_then(|s| parse_locale_tag(&s, true)) {
        return l;
    }
    Lang::En
}

// ---------------------------------------------------------------------------
// Generic / Shared labels
// ---------------------------------------------------------------------------

pub fn na_label(lang: Lang) -> &'static str {
    lang.t("N/A", "未采集")
}

pub fn none_found_label(lang: Lang) -> &'static str {
    lang.t("none", "未发现")
}

pub fn unknown_label(lang: Lang) -> &'static str {
    lang.t("unknown", "未知")
}

pub fn list_sep(lang: Lang) -> &'static str {
    lang.t(", ", "、")
}

pub fn clause_sep(lang: Lang) -> &'static str {
    lang.t("; ", "；")
}

// ---------------------------------------------------------------------------
// L0 Labels, Units & Sources
// ---------------------------------------------------------------------------

pub fn metric_label(metric: &str, lang: Lang) -> &'static str {
    match metric {
        "cpu" => "CPU",
        "memory" => lang.t("Memory Working Set", "内存工作集"),
        "qps" => lang.t("Request Rate", "请求速率"),
        "backlog" => lang.t("Backlog", "待处理任务"),
        _ => lang.t("Metric", "指标"),
    }
}

pub fn metric_unit(metric: &str, lang: Lang) -> &'static str {
    match metric {
        "cpu" => lang.t("cores", "核"),
        "memory" => "MiB",
        "qps" => lang.t("req/s", "次/秒"),
        "backlog" => lang.t("jobs", "个"),
        _ => "",
    }
}

pub fn source_label(src: &str, lang: Lang) -> String {
    match src {
        "synthetic" => lang
            .t("Synthetic Demo · Non-Live", "合成演示 · 非实测")
            .into(),
        "kubernetes-snapshot" => lang
            .t("Kubernetes · Snapshot", "Kubernetes · 单次快照")
            .into(),
        "prometheus-range" => lang
            .t("Prometheus · Range Export", "Prometheus · 区间导出")
            .into(),
        "prometheus-live" => lang
            .t(
                "Prometheus · Read-Only History",
                "Prometheus · 只读历史查询",
            )
            .into(),
        "kubernetes-live" => lang
            .t("Kubernetes · Read-Only Snapshot", "Kubernetes · 只读快照")
            .into(),
        other => other.into(),
    }
}

// ---------------------------------------------------------------------------
// Planning Markdown
// ---------------------------------------------------------------------------

pub fn plan_review_title(level: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("# LoadCompass {level} Plan Review"),
        Lang::Zh => format!("# LoadCompass {level} 计划审查"),
    }
}

pub fn plan_load_heading(lang: Lang) -> &'static str {
    lang.t("## Load Model", "## 负载模型")
}

pub fn plan_isolation_heading(level: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("## {level} Isolation Boundary"),
        Lang::Zh => format!("## {level} 隔离边界"),
    }
}

pub fn plan_chain_heading(lang: Lang) -> &'static str {
    lang.t("## L3 Multi-Service Chain Topology", "## L3 多服务链路拓扑")
}

pub fn plan_scenarios_heading(lang: Lang) -> &'static str {
    lang.t("## Scenarios", "## 场景")
}

// ---------------------------------------------------------------------------
// Diagnosis Verdicts, Labels & Messages
// ---------------------------------------------------------------------------

pub fn diag_verdict_meta(v: &str, lang: Lang) -> (&str, &'static str) {
    match v {
        "verified_lower_bound" => (lang.t("Verified Lower Bound", "已验证容量下界"), "ok"),
        "threshold_breached" => (lang.t("Threshold Breached", "未达标 · 突破阈值"), "bad"),
        "invalid_measurement" => (lang.t("Invalid Measurement", "测量失真 · 结论无效"), "bad"),
        "inconclusive" => (lang.t("Inconclusive", "证据不足 · 无法确立下界"), "warn"),
        other => (other, ""),
    }
}

pub fn compare_verdict_meta(v: &str, lang: Lang) -> (&str, &'static str) {
    match v {
        "no_regression" => (
            lang.t("Comparable · No Regression", "可比 · 未检测到回归"),
            "ok",
        ),
        "regressed" => (
            lang.t("Comparable · Regression Detected", "可比 · 检测到性能退化"),
            "bad",
        ),
        "scaling_linear" => (
            lang.t(
                "Scaling Audit · Linear Scaling",
                "多副本扩展审计 · 线性扩展健康",
            ),
            "ok",
        ),
        "scaling_sublinear" => (
            lang.t(
                "Scaling Audit · Sub-linear / Contention Detected",
                "多副本扩展审计 · 亚线性/并发争用",
            ),
            "bad",
        ),
        "not_comparable" => (
            lang.t(
                "Not Comparable · Verdict Blocked",
                "条件不可比 · 拒绝判定回归",
            ),
            "warn",
        ),
        other => (other, ""),
    }
}

pub fn dim_label(d: &str, lang: Lang) -> &str {
    match d {
        "scenario_and_load" => lang.t("Scenario & Load", "场景与负载"),
        "revision" => lang.t("Revision", "版本"),
        "quota_and_replicas" => lang.t("Quota & Replicas", "配额与副本"),
        "data_scale" => lang.t("Data Scale", "数据规模"),
        "sampling" => lang.t("Sampling", "采样口径"),
        "dependencies" => lang.t("Dependencies", "依赖边界"),
        other => other,
    }
}

pub fn delta_label(k: &str, lang: Lang) -> &str {
    match k {
        "steady_rps" => lang.t("Steady Arrival Rate", "稳态到达速率"),
        "business_request_success_rate" => lang.t("Business Request Success", "请求级业务成功率"),
        "business_iteration_success_rate" => {
            lang.t("Business Iteration Success", "迭代级业务成功率")
        }
        "http_error_rate" => lang.t("HTTP Error Rate", "HTTP 错误率"),
        "p95_latency_ms" => lang.t("P95 Latency", "P95 延迟"),
        "p99_latency_ms" => lang.t("P99 Latency", "P99 延迟"),
        "service_cpu_peak_cores" => lang.t("Service CPU Peak", "服务端 CPU 峰值"),
        "service_memory_peak_mib" => lang.t("Service Memory Peak", "服务端内存峰值"),
        other => other,
    }
}

pub fn action_label(a: &str, lang: Lang) -> &str {
    match a {
        "optimize_dominant_trace_span" => lang.t(
            "Optimize Dominant Bottleneck Span & Retest",
            "优化链路热点瓶颈并同条件复测",
        ),
        "tune_async_worker_concurrency" => lang.t(
            "Tune Async Worker / Consumer Concurrency & Retest",
            "调整异步 Worker / 消费并发度并同档复测",
        ),
        "fix_async_queue_fairness" => lang.t(
            "Fix Async Queue Scheduling Fairness & Retest",
            "修复异步队列调度公平性 / 饥饿问题并复测",
        ),
        "raise_max_concurrency_and_replan" => lang.t(
            "Raise max_concurrency & Re-review Plan",
            "调高并发上限并重审计划",
        ),
        "relieve_load_generator_headroom" => {
            lang.t("Relieve Load Generator Headroom", "释放压测机资源余量")
        }
        "relieve_mock_dependency_fixture" => lang.t(
            "Relieve Mock Dependency Fixture Overload",
            "解除 Mock 依赖夹具过载",
        ),
        "verify_steady_arrival_pacing" => lang.t(
            "Inspect Arrival Drops & Latency Spikes",
            "核查掉速与延迟尖峰时间桶",
        ),
        "collect_service_range_metrics" => lang.t(
            "Collect Aligned Service Range Metrics",
            "补齐服务端区间时序观测",
        ),
        "increase_service_sampling_coverage" => lang.t(
            "Increase Service Sampling Coverage",
            "提高服务端采样点覆盖度",
        ),
        "attach_dependency_series" => {
            lang.t("Attach Dependency Time-Series", "补充下游依赖时间窗观测")
        }
        "inspect_business_assertion_failures" => lang.t(
            "Inspect Business Assertion Failures",
            "排查业务断言失败响应",
        ),
        "inspect_async_terminal_failures" => lang.t(
            "Inspect Async Terminal Failures & Timeouts",
            "排查异步任务终态失败与超时",
        ),
        "step_up_next_load_tier" => lang.t(
            "Step Up to Next Load Tier Under Same Conditions",
            "保持同条件进入下一压测档位",
        ),
        "rerun_complete_steady_window" => {
            lang.t("Rerun With Complete Steady Window", "补齐完整稳态窗后重测")
        }
        other => other,
    }
}

pub fn hyp_label(c: &str, lang: Lang) -> &str {
    match c {
        "GENERATOR_BOTTLENECK" => lang.t("Load Generator Bottleneck", "发压端受限"),
        "MOCK_DEPENDENCY_SATURATED" => lang.t(
            "Mock Dependency Fixture Overloaded (Measurement Distorted)",
            "Mock 依赖夹具过载（测量失真）",
        ),
        "CONTAINER_CPU_THROTTLING" => lang.t("Container CPU CFS Throttling", "容器 CPU CFS 限流"),
        "NODE_NOISY_NEIGHBOR" => lang.t("Host Node Noisy Neighbor", "宿主机节点邻居抢占"),
        "CONNECTION_POOL_EXHAUSTION" => {
            lang.t("DB Connection Pool Exhaustion", "数据库连接池排队耗尽")
        }
        "JVM_GC_STALL" => lang.t("High JVM GC Pause Ratio", "JVM GC 停顿过高"),
        "JVM_LOCK_CONTENTION" => lang.t(
            "JVM Lock Contention (BLOCKED Threads)",
            "JVM 同步锁竞争（BLOCKED 线程）",
        ),
        "INGRESS_OR_GATEWAY_QUEUEING" => lang.t(
            "Ingress / Gateway Queueing or Rate-Limiting",
            "Ingress / 网关层排队或限流",
        ),
        "EXTERNAL_IO_OR_DOWNSTREAM_RPC_BOTTLENECK" => lang.t(
            "Downstream External RPC / HTTP Blocking",
            "下游外部 RPC / HTTP 调用阻塞",
        ),
        "NETWORK_OR_TLS_BOTTLENECK" => lang.t(
            "Connect/TLS Overhead or Pod Packet Drops",
            "建连/TLS 或网络丢包",
        ),
        "DB_ENGINE_BOTTLENECK" => lang.t(
            "Database Engine Bottleneck (Full Scan / Temp Spill / Lock / Fsync)",
            "数据库引擎内部瓶颈（全表扫描 / 临时表落盘 / 锁等待 / 刷盘）",
        ),
        "CACHE_ENGINE_BOTTLENECK" => lang.t(
            "Cache Engine Bottleneck (Low Hit Ratio / Evictions / Memory / Blocked Clients)",
            "缓存引擎内部瓶颈（低命中率 / 内存驱逐 / 碎片 / 阻塞客户端）",
        ),
        "MQ_ENGINE_BOTTLENECK" => lang.t(
            "Message Queue Bottleneck (Consumer Lag / Partition Skew / Unacked Backlog)",
            "消息队列内部瓶颈（消费积压增长 / 分区倾斜 / 未确认堆积）",
        ),
        "MIDDLEWARE_ENGINE_BOTTLENECK" => lang.t(
            "Middleware Engine Bottleneck (Search / NoSQL / Cache / Custom Exporter)",
            "中间件引擎内部瓶颈（搜索 / NoSQL / 缓存 / 自定义画像）",
        ),
        "GATEWAY_ENGINE_BOTTLENECK" => lang.t(
            "Gateway / Ingress Engine Bottleneck (5xx / 429 Rate Limit / Overflow)",
            "网关 / Ingress 引擎瓶颈（5xx / 429 限流 / 连接池溢出）",
        ),
        "RUNTIME_BOTTLENECK" => lang.t(
            "Application Runtime Saturation (GC / Event Loop / Worker / Queue)",
            "应用运行时饱和瓶颈（GC / 事件循环 / 协程 / Worker 队列）",
        ),
        "CPU_PROFILE_HOTSPOT" => lang.t(
            "Application CPU Profile Hotspot (pprof / Pyroscope)",
            "应用 CPU 热点函数瓶颈（pprof / Pyroscope 剖析）",
        ),
        "DEPENDENCY_BOTTLENECK" => {
            lang.t("Downstream Dependency Degradation", "下游依赖异常/慢响应")
        }
        "SERVICE_RESOURCE_SATURATION" => {
            lang.t("Service Container Resource Saturation", "服务容器资源触顶")
        }
        "NON_CPU_TTFB_BOTTLENECK" => lang.t(
            "Non-CPU TTFB Bottleneck (App / Downstream)",
            "非容器 CPU 瓶颈（服务端/下游 TTFB 阻塞）",
        ),
        "INTERNAL_CONTENTION_OR_LOGIC_DEFECT" => lang.t(
            "Internal Contention or Unobserved Dependency",
            "应用内部阻塞或未观测依赖",
        ),
        "ASYNC_QUEUE_STARVATION_OR_UNFAIR_SCHEDULING" => lang.t(
            "Async Queue Starvation or Unfair Scheduling",
            "异步队列调度不公平 / 任务饥饿",
        ),
        "ASYNC_WORKER_CONCURRENCY_UNDERPROVISIONED" => lang.t(
            "Async Worker / Consumer Concurrency Underprovisioned",
            "异步 Worker / 消费并发度偏低导致本地排队",
        ),
        "ASYNC_TERMINAL_OR_BACKLOG_BOTTLENECK" => lang.t(
            "Async Worker Consumption or Write-Lock Backlog",
            "后台异步消费或写锁积压瓶颈",
        ),
        "L2_ISOLATION_OR_CLEANUP_DEFECT" => lang.t(
            "L2/L3 Isolation Probe or Cleanup Verification Defect",
            "L2/L3 隔离防误路由或清理核验缺陷",
        ),
        "CHAIN_HOP_BOTTLENECK" => {
            lang.t("Multi-Service Chain Hop Bottleneck", "多服务全链路瓶颈定位")
        }
        "CHAIN_RETRY_STORM" => lang.t(
            "Cross-Service Retry Storm & Timeout/Backpressure Cascade",
            "跨服务重试风暴与超时/背压级联放大",
        ),
        "TRACE_SPAN_BOTTLENECK" => lang.t(
            "Internal Trace Span Bottleneck (SQL / Downstream RPC)",
            "链路内部 Span 热点瓶颈（慢 SQL / 下游 RPC）",
        ),
        other => other,
    }
}

pub fn hyp_next_step(c: &str, lang: Lang) -> Option<&'static str> {
    match c {
        "EXTERNAL_IO_OR_DOWNSTREAM_RPC_BOTTLENECK" => Some(lang.t(
            "Inspect slow or sequential downstream HTTP/RPC calls inside the app; if downstream cannot be changed immediately, add parallel fan-out, short-TTL caching, and timeout/circuit-breaker protection upstream.",
            "排查应用内部发起的下游 HTTP/RPC 串行或慢调用；若下游短期不可改，优先在上游落地并行调用、短 TTL 缓存及超时降级/限流保护。",
        )),
        "NON_CPU_TTFB_BOTTLENECK" => Some(lang.t(
            "Do not blindly scale Pods; attach runtime/tracing telemetry and inspect slow SQL, connection pool waiting, or downstream calls first.",
            "先不扩 Pod；接入应用运行时/链路观测，优先排查慢 SQL、连接池排队或下游远程调用。",
        )),
        "CONTAINER_CPU_THROTTLING" => Some(lang.t(
            "Review container CPU limits vs. application thread pools, eliminate CFS throttling, and retest under identical conditions.",
            "核对容器 CPU Limit 与应用并发/线程池配置，消除 CFS CPU 限流后同条件复测。",
        )),
        "NODE_NOISY_NEIGHBOR" => Some(lang.t(
            "Inspect high-load neighbor Pods on the same host node or isolate scheduling before retesting.",
            "排查同宿主机高负载邻居 Pod 或尝试调度隔离后复测。",
        )),
        "CONNECTION_POOL_EXHAUSTION" => Some(lang.t(
            "Inspect slow queries, long transactions, and DB pool max size to eliminate pending queue waits.",
            "排查数据库慢查询、长事务与连接池上限配置，消除连接排队。",
        )),
        "JVM_GC_STALL" => Some(lang.t(
            "Review heap sizing, allocation hotspots, and GC logs to reduce GC pause overhead.",
            "检查堆内存配置、对象分配热点与 GC 日志，降低 GC 停顿占比。",
        )),
        "JVM_LOCK_CONTENTION" => Some(lang.t(
            "Capture thread dumps (jstack) during load to pinpoint lock holders and contention hotspots.",
            "采集压测期间线程堆栈（jstack）定位同步锁持有点与争用热点。",
        )),
        "INGRESS_OR_GATEWAY_QUEUEING" => Some(lang.t(
            "Inspect Ingress/gateway connection pools, rate-limit rules, and upstream forwarding timeouts.",
            "检查 Ingress/网关连接池、限流规则与上游超时转发配置。",
        )),
        "NETWORK_OR_TLS_BOTTLENECK" => Some(lang.t(
            "Inspect Keep-Alive connection reuse, TLS handshake overhead, and container packet drops.",
            "排查网关 Keep-Alive 连接复用、TLS 握手开销与容器网络丢包。",
        )),
        "DB_ENGINE_BOTTLENECK" => Some(lang.t(
            "Inspect top slow SQL plans (EXPLAIN), missing indexes, disk temp-table/sort spills, row-lock contention, or WAL/redo fsync saturation on the database engine before scaling app Pods or connection pools.",
            "优先核查数据库慢 SQL 执行计划（EXPLAIN）、缺失索引、临时表/排序落盘、行锁争用或 WAL/redo 刷盘饱和，解除数据库引擎瓶颈后再评估应用扩容或连接池。",
        )),
        "CACHE_ENGINE_BOTTLENECK" => Some(lang.t(
            "Inspect cache key TTL/eviction policy, maxmemory sizing, hot/missing keys causing cache misses, slow commands (SLOWLOG), and blocking list/stream operations before scaling application Pods.",
            "优先排查缓存键 TTL 与淘汰策略、maxmemory 内存配额、缓存穿透/击穿导致的低命中率、慢命令（SLOWLOG）与阻塞操作，勿盲目扩容应用 Pod。",
        )),
        "MQ_ENGINE_BOTTLENECK" => Some(lang.t(
            "Inspect consumer concurrency/prefetch, hot partition/queue key skew, slow message handlers, and broker replication or redelivery storms until consumer lag stops growing under load.",
            "优先排查消费者并发度与 prefetch、热点分区/队列路由倾斜、单条消费慢处理及 Broker 副本/重投递异常，确保压测窗内消费积压不再上涨。",
        )),
        "MIDDLEWARE_ENGINE_BOTTLENECK" => Some(lang.t(
            "Inspect the saturated middleware engine signals (thread-pool rejections, heap/memory pressure, lock queues, evictions, or query latency) before scaling upstream application Pods.",
            "优先排查受限中间件的内部引擎指标（线程池拒绝、堆/内存压力、锁队列、键驱逐或查询耗时），解除中间件瓶颈后再评估应用扩容。",
        )),
        "GATEWAY_ENGINE_BOTTLENECK" => Some(lang.t(
            "Inspect Ingress/API gateway rate-limit policies (429), upstream circuit-breaker limits, keep-alive pools, and upstream 5xx timeouts before blaming application code.",
            "优先核查 Ingress / API 网关限流策略（429）、上游熔断与连接池上限（overflow）、Keep-Alive 复用与上游超时配置，再排查应用内部逻辑。",
        )),
        "RUNTIME_BOTTLENECK" => Some(lang.t(
            "Inspect language runtime saturation signals (GC pauses, event-loop blocking, goroutine leaks, Tokio/worker queue depth, or FD limits) and profile hotspots before scaling blindly.",
            "优先排查应用语言运行时饱和指标（GC 停顿、事件循环阻塞、协程堆积、Tokio/Worker 队列积压或 FD 上限）并结合热点剖析，避免盲目扩容。",
        )),
        "CPU_PROFILE_HOTSPOT" => Some(lang.t(
            "Optimize the top CPU-consuming functions identified in the attached CPU profile (serialization, regex/hashing, allocations, or lock spinning) before scaling container CPU quotas.",
            "优先优化剖析报告中占比最高的热点函数（序列化、正则/哈希、热点内存分配或锁自旋），消除纯计算瓶颈后再评估横向扩容或调整 CPU 配额。",
        )),
        "DEPENDENCY_BOTTLENECK" => Some(lang.t(
            "Correlate dependency logs, slow queries, and saturation during latency/error spike buckets.",
            "按延迟/错误尖峰时间桶核对下游依赖日志、慢查询与资源饱和度。",
        )),
        "SERVICE_RESOURCE_SATURATION" => Some(lang.t(
            "Profile CPU/memory hotspots before adjusting algorithms, replica counts, or resource limits.",
            "剖析热点 CPU/内存占用，评估算法优化或按需调整副本/资源配额。",
        )),
        "GENERATOR_BOTTLENECK" => Some(lang.t(
            "Resolve load generator concurrency limits or host saturation before re-measuring service capacity.",
            "先解决发压机并发上限或宿主余量不足，再重新验证服务真实承载力。",
        )),
        "MOCK_DEPENDENCY_SATURATED" => Some(lang.t(
            "Relieve sandbox mock Pod CPU/memory pressure (disable unbounded request journals/logs, raise mock worker threads or container limits) before re-measuring target service capacity.",
            "先解除沙盒 Mock Pod 的 CPU/内存过载（关闭无界请求日志留存、调大 Mock 线程数或容器限额），再重新验证被测服务真实承载力。",
        )),
        "INTERNAL_CONTENTION_OR_LOGIC_DEFECT" => Some(lang.t(
            "Inspect application error logs, internal locks, and unobserved downstream calls during failing buckets.",
            "按失败或慢响应时间桶排查应用错误日志、内部锁及未观测下游。",
        )),
        "ASYNC_QUEUE_STARVATION_OR_UNFAIR_SCHEDULING" => Some(lang.t(
            "Inspect task claim ordering keys, cursor advancement, priority aging, or shard/row-lock skew so earlier tasks are not starved by newly arriving tasks; fix scheduling fairness before raising worker concurrency.",
            "优先排查异步任务拉取排序键（如随机 ID 字典序扫描）、游标轮转、优先级防饥饿或热点分片锁，先消除“后到先跑、先到饿死”的调度偏向，再评估并发度扩容。",
        )),
        "ASYNC_WORKER_CONCURRENCY_UNDERPROVISIONED" => Some(lang.t(
            "Increase your service's async worker / consumer concurrency setting to the suggested range below (reserving DB pool and CPU headroom for synchronous APIs), then retest under the same tier.",
            "将目标服务的异步 Worker / 消费并发度配置上调至下方建议区间（同时为同步接口预留连接池与 CPU 余量），随后按同档负载复测验证队列是否消退。",
        )),
        "ASYNC_TERMINAL_OR_BACKLOG_BOTTLENECK" => Some(lang.t(
            "Inspect async worker throughput, queue backlog, DB write-lock contention, and retry/DLQ logs.",
            "排查后台异步 Worker 消费速率、任务队列积压、数据库写锁争用及失败重试日志。",
        )),
        "L2_ISOLATION_OR_CLEANUP_DEFECT" => Some(lang.t(
            "Fix unmarked-write rejection, late-callback rejection, or cleanup endpoints before re-running.",
            "先修复目标服务的无标记写入拒绝逻辑、晚到回调拦截或清理路径，再重新执行验证。",
        )),
        "CHAIN_HOP_BOTTLENECK" => Some(lang.t(
            "Profile the dominant service/stage in the chain (resources, queue consumption, retries), optimize it, and retest under the same topology.",
            "优先剖析全链路占比最高的服务/阶段，结合该服务的容器资源、队列消费速率与重试日志做针对性优化，再以相同拓扑复测对比。",
        )),
        "CHAIN_RETRY_STORM" => Some(lang.t(
            "Add bounded retry budgets with exponential backoff + jitter, align upstream/downstream deadlines (upstream timeout > downstream timeout), and enforce circuit breaking / shed load before retrying saturated hops.",
            "为上游调用增加重试预算上限与指数退避抖动（backoff + jitter），对齐上下游超时（上游截止时间 > 下游超时），并在下游出现超时或背压时先熔断/限流而非持续重试放大负载。",
        )),
        "TRACE_SPAN_BOTTLENECK" => Some(lang.t(
            "Optimize the dominant SQL statement or downstream RPC span shown in the Distributed Trace Breakdown below (eliminate N+1 loops, add indexes/batching, or parallelize/cache slow external calls), then retest under identical conditions.",
            "优先优化下方「分布式链路 Span 拆解」中占比最高的慢 SQL 或下游 RPC（消除 N+1 循环查询、补充索引/批量查询，或对慢下游做并行化/短 TTL 缓存），随后同条件复测验证。",
        )),
        _ => None,
    }
}

pub fn layer_label(l: &str, lang: Lang) -> &str {
    match l {
        "generator" => lang.t("Load Generator & Concurrency", "发压机与并发"),
        "network_tls" => lang.t("Network Connect & TLS", "网络建连与 TLS"),
        "payload_transfer" => lang.t("Payload Transfer", "响应体传输"),
        "pod_resources" => lang.t("Pod Resources & CFS Throttling", "Pod 资源与 CFS 限流"),
        "host_node" => lang.t("Host Node", "宿主机节点"),
        "app_runtime_and_dependencies" => {
            lang.t("App Runtime & Dependencies", "应用运行时与下游依赖")
        }
        other => other,
    }
}

pub fn layer_status_meta(s: &str, lang: Lang) -> (&str, &'static str) {
    match s {
        "cleared" => (lang.t("✓ Cleared", "✓ 已排除"), "ok"),
        "suspect" => (lang.t("● Suspect", "● 瓶颈聚焦"), "bad"),
        "blind_spot" => (lang.t("○ Blind Spot", "○ 观测盲区"), "warn"),
        "unknown" => (lang.t("○ Incomplete", "○ 采样不完整"), "warn"),
        other => (other, ""),
    }
}

pub fn conf_label(c: &str, lang: Lang) -> &str {
    match c {
        "high" => lang.t("High Confidence", "高置信度"),
        "medium" => lang.t("Medium Confidence", "中置信度"),
        "low" => lang.t("Low Confidence", "低置信度"),
        other => other,
    }
}

pub fn cap_label(c: &str, lang: Lang) -> &str {
    match c {
        "ingress" => lang.t("Ingress Gateway Metrics", "Ingress 网关指标"),
        "jvm_runtime" => lang.t("JVM Runtime Metrics", "JVM 运行时指标"),
        "http_app_metrics" => lang.t("App HTTP Duration Metrics", "应用内部 HTTP 耗时"),
        "database_exporter" => lang.t("Database Exporter", "数据库 Exporter"),
        "cache_exporter" => lang.t("Cache Exporter", "缓存 Exporter"),
        "mq_exporter" => lang.t("MQ Exporter", "消息队列 Exporter"),
        other => other,
    }
}

pub fn severity_meta(s: &str, lang: Lang) -> (&str, &'static str) {
    match s {
        "invalidates_bound" => (lang.t("Invalidates Bound", "阻断下界"), "bad"),
        "limits_conclusion" => (lang.t("Caveat", "边界提示"), "warn"),
        other => (other, "warn"),
    }
}

pub fn iso_domain_label(d: &str, lang: Lang) -> &str {
    match d {
        "credentials" => lang.t("Credentials", "凭据"),
        "database" => lang.t("Database", "数据库"),
        "cache" => lang.t("Cache", "缓存"),
        "queue" => lang.t("Queue", "消息队列"),
        "scheduler" => lang.t("Scheduler", "定时任务"),
        "external_calls" => lang.t("External Calls", "外部调用"),
        other => other,
    }
}

pub fn iso_mode_meta(m: &str, lang: Lang) -> (&str, &'static str) {
    match m {
        "isolated" => (lang.t("Isolated", "独立隔离"), "ok"),
        "mock" => (lang.t("Mock Boundary", "模拟边界"), "warn"),
        "blocked" => (lang.t("Blocked", "已阻断"), "ok"),
        "shared" => (lang.t("Shared Risk", "共享风险"), "bad"),
        "unknown" => (lang.t("Unknown", "未知"), "bad"),
        other => (other, ""),
    }
}

pub fn chain_mode_meta(m: &str, lang: Lang) -> (&str, &'static str) {
    match m {
        "real_isolated" => (lang.t("Real Isolated", "真实隔离服务"), "ok"),
        "mock" => (lang.t("Mock Boundary", "模拟边界"), "warn"),
        "shared" => (lang.t("Shared Risk", "共享风险"), "bad"),
        "unknown" => (lang.t("Unknown", "未知"), "bad"),
        other => (other, ""),
    }
}

// ---------------------------------------------------------------------------
// Diagnosis Counterexample, Layer Audit, Hypothesis, Boundary & Retest Texts
// ---------------------------------------------------------------------------

pub fn ce_msg(code: &str, lang: Lang) -> &'static str {
    match code {
        "SERVICE_UNOBSERVED" => lang.t(
            "No service resource time-series provided; client metrics alone cannot establish a complete capacity lower bound.",
            "未提供服务端资源时序观测，不能仅凭客户端结果确立完整容量下界。",
        ),
        "SERVICE_SNAPSHOT_ONLY" => lang.t(
            "Service input is a single snapshot only and cannot reflect peaks or fluctuations during load.",
            "服务端输入仅为单次资源快照，无法反映压测期间的峰值与波动。",
        ),
        "SERVICE_REPLICA_CHANGED" => lang.t(
            "Desired replica count changed during the load window; cannot establish a stable-replica capacity lower bound.",
            "压测主窗内服务端期望副本数发生变化，无法确立稳定副本条件下的容量下界。",
        ),
        "SERVICE_WINDOW_MISMATCH" => lang.t(
            "Service observation range has no overlapping points with the load window.",
            "服务端观测时间窗与压测主窗无有效重叠点。",
        ),
        "SERVICE_METRICS_GAP" => lang.t(
            "Service CPU or memory has missing samples in the load window; gaps are never zero-filled and true peaks cannot be extrapolated.",
            "压测主窗内服务端 CPU 或内存存在缺测，空缺不补零且不可外推真实峰值。",
        ),
        "NO_RECOVERY_UNOBSERVED" => lang.t(
            "No post-load service recovery samples provided; cannot confirm resource or backlog drop.",
            "未提供停压后的服务端恢复窗样本，无法确认积压与资源是否回落。",
        ),
        "NO_RECOVERY_INCOMPLETE" => lang.t(
            "Service resources or backlog did not fully return to baseline after load stopped.",
            "停压后服务端资源或积压未观察到完全回落。",
        ),
        "DEPENDENCY_UNOBSERVED" => lang.t(
            "No downstream dependency telemetry provided; hidden DB, cache, or downstream bottlenecks cannot be ruled out.",
            "未提供下游依赖观测，无法排除隐藏的数据库、缓存或下游放大瓶颈。",
        ),
        "DEPENDENCY_MOCKED" => lang.t(
            "Mocked dependencies present; results cannot be extrapolated to real downstream capacity.",
            "存在模拟依赖，结果不可外推到真实下游承载能力。",
        ),
        "EXECUTION_TIMESERIES_MISSING" => lang.t(
            "Execution window or bucketed time-series metrics are missing (e.g., dry-run or legacy execution.json).",
            "缺少执行时间窗或分桶时序指标（例如 dry-run 或旧版 execution.json）。",
        ),
        "NO_STEADY_WINDOW" => lang.t(
            "Steady window duration after trimming boundaries is too short to establish a stable capacity lower bound.",
            "剔除首尾边界后的稳态窗时长不足，无法据此确立稳定容量下界。",
        ),
        "GENERATOR_SATURATED_COARSE" => lang.t(
            "Host 1-minute load average (posix-loadavg) is elevated and may reflect unrelated local processes; verify generator headroom.",
            "本机 1 分钟系统平均负载（posix-loadavg）偏高，可能包含其他本机进程干扰，请注意核对发压机余量。",
        ),
        "GENERATOR_SATURATED_CPU" => lang.t(
            "Load generator CPU utilization reached saturation threshold; results may be client-limited.",
            "压测机 CPU 占比达到过载阈值，结果可能受发压端能力限制。",
        ),
        "GENERATOR_SATURATED_MEM" => lang.t(
            "Load generator memory utilization reached saturation threshold; results may be client-limited.",
            "压测机内存占比达到过载阈值，结果可能受发压端能力限制。",
        ),
        "CONCURRENCY_CAPPED" => lang.t(
            "Active concurrency hit max_concurrency alongside dropped iterations or arrival shortfall; capped traffic must not be reported as service capacity.",
            "活跃并发触及 max_concurrency 上限并伴随掉迭代或到达率不足，禁止将受限流量误判为服务容量。",
        ),
        "ARRIVAL_RATE_SHORTFALL_RATIO" => lang.t(
            "Steady-window arrival rate fell below the planned minimum; capacity cannot be claimed at the planned rate.",
            "稳态窗实际到达速率低于计划下限，不能按计划速率宣称容量。",
        ),
        "ARRIVAL_RATE_SHORTFALL_DROPPED" => lang.t(
            "Dropped iteration ratio exceeded threshold; target load profile was not sustained.",
            "压测调度器丢弃迭代比例超过阈值，未按目标负载模型持续发压。",
        ),
        "ARRIVAL_RATE_UNSTABLE" => lang.t(
            "More than 20% of 1-second buckets in the steady window dropped severely below target rate, distorting load pacing.",
            "尽管总量接近计划，但稳态窗内超过 20% 的秒级时间桶显著掉速，负载节奏失真。",
        ),
        "MISROUTING_PROBE_FAILED" => lang.t(
            "Pre-flight misrouting probe was not rejected as expected; write load was aborted to protect shared resources.",
            "发压前防误路由探针未按预期拒绝无标记写入，已阻断写入压测以防污染共享资源。",
        ),
        "SUBMIT_OK_TERMINAL_FAILED" => lang.t(
            "Write/async submission appeared to succeed (e.g., HTTP 200/202), but background tasks failed or timed out; acceptance must not be mistaken for completion.",
            "写入/异步受理看似成功（如 HTTP 200/202），但后台任务终态失败或超时，禁止将受理成功误判为业务完成。",
        ),
        "DRAIN_INCOMPLETE" => lang.t(
            "In-flight async tasks did not all reach terminal state within the post-load drain window.",
            "停压后在途异步任务未在排空窗口内全部到达终态，存在积压或超时滞留。",
        ),
        "CLEANUP_FAILED" => lang.t(
            "Post-run cleanup endpoint failed; cannot confirm isolated test data was removed.",
            "隔离写入压测后的清理接口执行失败，无法确认测试数据已清除。",
        ),
        "RESIDUE_DETECTED" => lang.t(
            "Post-cleanup residue check was non-zero; leftover records or orphan tasks remain in the isolated environment.",
            "清理后残留核验未归零，隔离环境中仍存在未清理记录或孤儿任务。",
        ),
        "LATE_CALLBACK_PROBE_FAILED" => lang.t(
            "Pre-flight late/unmarked callback probe was not rejected as expected; cross-isolation callback contamination risk exists.",
            "发压前晚到/无标记回调探针未被预期拒绝，存在跨隔离域晚到回调污染风险。",
        ),
        "CHAIN_TRACE_UNAVAILABLE" => lang.t(
            "Failed to collect correlated multi-hop traces; multi-service bottleneck attribution unavailable.",
            "未能采集到有效的全链路逐跳关联记录，无法定位多服务瓶颈。",
        ),
        "HTTP_OK_BUSINESS_FAILED" => lang.t(
            "HTTP transport succeeded, but request-level or iteration-level business assertions failed; HTTP 200 must not be reported as business success.",
            "HTTP 传输看似正常，但请求级或迭代级业务断言失败，禁止将 HTTP 200 误判为业务达标。",
        ),
        _ => "",
    }
}

pub fn ce_coarse_sampling_msg(min_obs: usize, step: i64, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Service load window covered only {min_obs} valid points (step {step}s), below the minimum required points."
        ),
        Lang::Zh => format!(
            "服务端主窗仅覆盖 {min_obs} 个有效点（步长 {step}s），低于最小采样点要求。"
        ),
    }
}

pub fn ce_early_stop_msg(status: &str, reason: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Run ended early (status={status}, reason={reason})."),
        Lang::Zh => format!("本次运行提前结束（status={status}, reason={reason}）。"),
    }
}

pub fn ce_iso_mock_msg(domains: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Isolation contract includes mocked dependencies ({domains}); mocked downstream capacity cannot be extrapolated to production."
        ),
        Lang::Zh => format!(
            "隔离声明包含模拟依赖（{domains}），模拟下游的容量不能外推到真实生产。"
        ),
    }
}

pub fn ce_chain_retry_msg(traces: usize, retries: i64, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Significant retry amplification observed across chain ({retries} retries across {traces} traces); inspect downstream jitter or timeout settings."
        ),
        Lang::Zh => format!(
            "全链路观测到明显重试放大（{traces} 条链路累计重试 {retries} 次），需核查下游抖动或超时阈值。"
        ),
    }
}

pub fn ce_chain_mock_boundary_msg(mocks: &[String], diffs_len: usize, lang: Lang) -> String {
    match lang {
        Lang::En => {
            let mut parts = Vec::new();
            if !mocks.is_empty() {
                parts.push(format!("mock services: {}", mocks.join(", ")));
            }
            if diffs_len > 0 {
                parts.push(format!("environment diffs: {diffs_len}"));
            }
            format!(
                "Chain still includes mocked boundaries or environment differences ({}); conclusions must carry these caveats.",
                parts.join("; ")
            )
        }
        Lang::Zh => {
            let mut parts = Vec::new();
            if !mocks.is_empty() {
                parts.push(format!("模拟服务：{}", mocks.join(", ")));
            }
            if diffs_len > 0 {
                parts.push(format!("环境差异：{diffs_len} 项"));
            }
            format!(
                "全链路仍含模拟边界或与生产存在环境差异（{}），结论须附带该边界说明。",
                parts.join("；")
            )
        }
    }
}

pub fn recovery_backlog_detail(val: f64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Non-zero backlog remaining at end of recovery window (backlog={val})"),
        Lang::Zh => format!("停压恢复窗末尾仍有积压 backlog={val}"),
    }
}

pub fn recovery_cpu_detail(lang: Lang) -> String {
    lang.t(
        "CPU did not clearly drop back toward baseline by end of recovery window",
        "停压恢复窗末尾 CPU 未明显回落",
    )
    .into()
}

pub fn layer_summary(
    layer: &str,
    status: &str,
    has_partial_pod: bool,
    missing_caps: &[String],
    lang: Lang,
) -> String {
    match (layer, status) {
        ("generator", "suspect") => lang.t(
            "Load generator hit concurrency cap or resource saturation; client-side bottleneck.",
            "压测机并发触顶或资源过载，发压端受限。",
        ).into(),
        ("generator", "cleared") => lang.t(
            "Load generator headroom and concurrency are healthy; client bottleneck ruled out.",
            "压测机余量与并发正常，已排除发压端瓶颈。",
        ).into(),
        ("generator", _) => lang.t("Generator headroom samples unavailable.", "缺少压测机余量采样。").into(),

        ("network_tls", "suspect") => lang.t(
            "High connect/TLS latency share or Pod network packet drops observed.",
            "建连/TLS 耗时占比高或出现 Pod 网络丢包。",
        ).into(),
        ("network_tls", "cleared") => lang.t(
            "Low connect/TLS overhead and zero packet drops; network handshake bottleneck ruled out.",
            "建连与 TLS 开销低且无丢包，已排除客户端建连瓶颈。",
        ).into(),
        ("network_tls", _) => lang.t("HTTP phase timing breakdown unavailable.", "无阶段耗时拆解数据。").into(),

        ("payload_transfer", "suspect") => lang.t(
            "Response transfer share is high; inspect payload size or network bandwidth.",
            "响应体传输耗时占比偏高，需排查大报文或带宽。",
        ).into(),
        ("payload_transfer", "cleared") => lang.t(
            "Response transfer overhead is minimal; payload/bandwidth bottleneck ruled out.",
            "响应体传输开销低，已排除大报文传输瓶颈。",
        ).into(),
        ("payload_transfer", _) => lang.t("Response transfer timing unavailable.", "无传输阶段耗时数据。").into(),

        ("pod_resources", "suspect") => lang.t(
            "Container resources approached limits, experienced CFS CPU throttling, or restarted in window.",
            "容器资源接近限额、发生 CFS CPU 限流或主窗内重启。",
        ).into(),
        ("pod_resources", "cleared") => lang.t(
            "Container CPU, memory, CFS throttling, and restarts are all healthy; do not blindly scale Pods.",
            "容器 CPU、内存、CFS 限流与重启均正常，不建议盲目扩容 Pod。",
        ).into(),
        ("pod_resources", _) => {
            if has_partial_pod {
                lang.t(
                    "Too few service samples in load window; observed points show no CPU/memory/CFS saturation.",
                    "主窗内服务端采样点偏少，已测点位 CPU/内存/CFS 均未见饱和。",
                ).into()
            } else {
                lang.t("Aligned service container time-series unavailable.", "缺少对齐的服务端容器时序观测。").into()
            }
        }

        ("host_node", "suspect") => lang.t(
            "Host node CPU is near saturation; noisy-neighbor contention risk.",
            "宿主机节点 CPU 接近饱和，存在邻居资源抢占风险。",
        ).into(),
        ("host_node", "cleared") => lang.t(
            "Host node CPU has ample headroom; noisy-neighbor contention ruled out.",
            "宿主机节点 CPU 充裕，已排除节点邻居抢占。",
        ).into(),
        ("host_node", _) => lang.t("Host node CPU metrics unavailable.", "未采集到宿主机节点 CPU 指标。").into(),

        ("app_runtime_and_dependencies", "suspect") => lang.t(
            "TTFB dominates or DB pool/GC/dependency anomalies observed; bottleneck centers on app runtime or downstream.",
            "TTFB 主导或已观测到连接池/GC/下游异常，瓶颈聚焦在应用运行时或下游依赖。",
        ).into(),
        ("app_runtime_and_dependencies", "blind_spot") => match lang {
            Lang::En => {
                let what = if missing_caps.is_empty() {
                    "dependency".to_string()
                } else {
                    missing_caps.join(", ")
                };
                format!("Cluster Prometheus lacks {what} metrics; observability blind spot exists.")
            }
            Lang::Zh => {
                let what = if missing_caps.is_empty() {
                    "依赖".to_string()
                } else {
                    missing_caps.join(", ")
                };
                format!("集群 Prometheus 尚未接入 {what} 指标，存在可观测性盲区。")
            }
        },
        ("app_runtime_and_dependencies", _) => lang.t(
            "Application runtime and downstream dependencies are healthy.",
            "应用运行时与下游依赖均正常。",
        ).into(),
        _ => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn layer_evidence(
    layer: &str,
    lang: Lang,
    peak_vus_txt: &str,
    max_concurrency: i64,
    dropped: i64,
    gen_cpu: &str,
    hr_source: &str,
    conn_ms: &str,
    conn_sh: &str,
    net_drops: &str,
    recv_ms: &str,
    recv_sh: &str,
    cpu_rat: &str,
    mem_rat: &str,
    thr: &str,
    rst: &str,
    node_cpu: &str,
    node_cnt: i64,
    ttfb_ms: &str,
    ttfb_sh: &str,
    srv_avg: &str,
    hik_act: &str,
    hik_pnd: &str,
    gc: &str,
    blk: &str,
    wait: &str,
    missing_caps: &[String],
) -> String {
    match (layer, lang) {
        ("generator", Lang::En) => format!(
            "VU {peak_vus_txt}/{max_concurrency} · dropped {dropped} · generator load {gen_cpu} ({hr_source})"
        ),
        ("generator", Lang::Zh) => format!(
            "VU {peak_vus_txt}/{max_concurrency} · 掉迭代 {dropped} · 发压机负载 {gen_cpu} ({hr_source})"
        ),
        ("network_tls", Lang::En) => format!(
            "Connect+TLS P95 {conn_ms} ({conn_sh} of total) · Pod packet drops {net_drops}/s"
        ),
        ("network_tls", Lang::Zh) => format!(
            "建连+TLS P95 {conn_ms} (占总耗时 {conn_sh}) · Pod 丢包 {net_drops}/s"
        ),
        ("payload_transfer", Lang::En) => format!("Receiving P95 {recv_ms} ({recv_sh} of total)"),
        ("payload_transfer", Lang::Zh) => format!("响应传输 P95 {recv_ms} (占总耗时 {recv_sh})"),
        ("pod_resources", Lang::En) => format!(
            "CPU {cpu_rat} of limit · Mem {mem_rat} of limit · CFS throttled {thr} · restarts {rst}"
        ),
        ("pod_resources", Lang::Zh) => format!(
            "CPU 占限额 {cpu_rat} · 内存占限额 {mem_rat} · CFS 限流 {thr} · 窗内重启 {rst}"
        ),
        ("host_node", Lang::En) => format!("Host CPU peak {node_cpu} ({node_cnt} node(s))"),
        ("host_node", Lang::Zh) => format!("宿主机 CPU 峰值 {node_cpu} (关联节点 {node_cnt} 台)"),
        ("app_runtime_and_dependencies", Lang::En) => {
            let suffix = if missing_caps.is_empty() {
                String::new()
            } else {
                format!(" · missing {}", missing_caps.join(", "))
            };
            format!(
                "TTFB P95 {ttfb_ms} ({ttfb_sh} of total) · server avg {srv_avg} · Hikari active {hik_act}/pending {hik_pnd} · GC pause {gc} · threads blocked {blk}/waiting {wait}{suffix}"
            )
        }
        ("app_runtime_and_dependencies", Lang::Zh) => {
            let suffix = if missing_caps.is_empty() {
                String::new()
            } else {
                format!(" · 未接入 {}", missing_caps.join(", "))
            };
            format!(
                "TTFB P95 {ttfb_ms} (占总耗时 {ttfb_sh}) · 服务端均耗时 {srv_avg} · Hikari 活跃 {hik_act}/排队 {hik_pnd} · GC 停顿 {gc} · 线程 阻塞 {blk}/等待 {wait}{suffix}"
            )
        }
        _ => String::new(),
    }
}

pub fn hyp_summary(code: &str, lang: Lang) -> &'static str {
    match code {
        "GENERATOR_BOTTLENECK" => lang.t(
            "Load generator resources or concurrency limit capped the applied arrival rate.",
            "发压端资源或并发上限受限，导致目标到达率未能稳定施加到被测服务。",
        ),
        "MOCK_DEPENDENCY_SATURATED" => lang.t(
            "A sandbox mock dependency saturated CPU/memory, throttled, restarted, or errored during load, distorting measurement.",
            "压测沙盒中的 Mock 依赖在主窗内发生 CPU/内存饱和、CFS 限流、重启或报错，导致本次测量失真。",
        ),
        "CONTAINER_CPU_THROTTLING" => lang.t(
            "Significant container CFS CPU throttling occurred in the load window, which can inflate tail latency even at modest average CPU.",
            "容器在主窗内出现明显 CFS CPU 限流，即使平均 CPU 不高也可能导致尾延迟飙升。",
        ),
        "NODE_NOISY_NEIGHBOR" => lang.t(
            "Host node CPU is near saturation, indicating potential noisy-neighbor contention.",
            "Pod 所在宿主机节点 CPU 接近饱和，可能存在同节点邻居抢占。",
        ),
        "CONNECTION_POOL_EXHAUSTION" => lang.t(
            "Database connection pool waiting detected (hikaricp_connections_pending > 0).",
            "主窗内观测到数据库连接池排队等待（hikaricp_connections_pending > 0）。",
        ),
        "JVM_GC_STALL" => lang.t(
            "Elevated JVM GC pause ratio during the load window may directly amplify tail latency.",
            "主窗内 JVM GC 停顿占比偏高，可能直接放大接口尾延迟。",
        ),
        "JVM_LOCK_CONTENTION" => lang.t(
            "JVM BLOCKED threads observed during the load window, indicating synchronized lock contention.",
            "主窗内观测到 JVM BLOCKED 状态线程，存在同步锁竞争。",
        ),
        "INGRESS_OR_GATEWAY_QUEUEING" => lang.t(
            "Client TTFB far exceeds internal server processing time; bottleneck lies in Ingress/gateway queueing or rate-limiting.",
            "客户端 TTFB 远高于服务端内部处理耗时，瓶颈位于 Ingress/网关层排队或限流。",
        ),
        "NETWORK_OR_TLS_BOTTLENECK" => lang.t(
            "High connect/TLS latency share or Pod network packet drops observed.",
            "建连/TLS 耗时占比偏高或观测到 Pod 网络丢包。",
        ),
        "DB_ENGINE_BOTTLENECK" => lang.t(
            "Database engine metrics showed elevated full-table scans, on-disk temp/sort spills, lock waits/deadlocks, fsync I/O pressure, or connection saturation during load.",
            "数据库引擎在主窗内出现全表扫描激增、临时表/排序落盘、行锁/死锁等待、刷盘 I/O 压力或连接数饱和，直接拖慢应用请求。",
        ),
        "CACHE_ENGINE_BOTTLENECK" => lang.t(
            "Cache engine metrics showed key evictions, low hit ratio, memory/fragmentation pressure, blocked clients, or connection saturation during load.",
            "缓存引擎在主窗内出现键驱逐、命中率偏低、内存/碎片压力、客户端阻塞或连接数饱和，导致回源放大或响应变慢。",
        ),
        "MQ_ENGINE_BOTTLENECK" => lang.t(
            "Message queue telemetry showed growing consumer lag, hot partition/queue skew, elevated unacked messages, or broker replication/retry pressure during load.",
            "消息队列在主窗内出现消费积压持续增长、分区/队列倾斜、未确认消息堆积或 Broker 副本/重投递异常，成为异步处理主瓶颈。",
        ),
        "MIDDLEWARE_ENGINE_BOTTLENECK" => lang.t(
            "Middleware engine profile signals breached saturation thresholds during the load window.",
            "中间件引擎画像指标在主窗内触发饱和阈值，成为系统主要性能瓶颈。",
        ),
        "GATEWAY_ENGINE_BOTTLENECK" => lang.t(
            "Gateway / Ingress telemetry showed upstream 5xx errors, 429 rate-limit rejections, or circuit-breaker/queue overflow during load.",
            "网关 / Ingress 指标在主窗内出现上游 5xx、429 限流拒绝或连接池/熔断溢出，直接截断或拖慢请求。",
        ),
        "RUNTIME_BOTTLENECK" => lang.t(
            "Application language runtime telemetry breached saturation thresholds during load (GC pauses, event-loop lag, goroutine growth, worker queue depth, or FD exhaustion).",
            "应用语言运行时指标在主窗内触发饱和阈值（GC 停顿、事件循环阻塞、协程泄漏/暴涨、Worker 队列积压或句柄耗尽），直接拖慢响应。",
        ),
        "CPU_PROFILE_HOTSPOT" => lang.t(
            "Read-only CPU profile summary pinpointed dominant application CPU hotspots while SQL and downstream RPC overhead remained low.",
            "只读 CPU 剖析摘要在 SQL 与下游 RPC 占比较低的前提下精准定位到纯应用侧热点函数。",
        ),
        "DEPENDENCY_BOTTLENECK" => lang.t(
            "Downstream dependencies showed elevated errors, latency spikes, or saturation during load.",
            "下游依赖在同步压测窗内出现错误率抬升、延迟激增或高饱和，可能引发业务降级或响应变慢。",
        ),
        "SERVICE_RESOURCE_SATURATION" => lang.t(
            "Target service approached container resource limits or had OOM events in window.",
            "被测服务在主窗内接近资源上限或出现 OOM 记录，存在计算/内存瓶颈。",
        ),
        "L2_ISOLATION_OR_CLEANUP_DEFECT" => lang.t(
            "Pre-flight misrouting probe, late-callback probe, cleanup, or residue verification failed; fix isolation/cleanup paths before retesting.",
            "隔离写入/全链路的防误路由拦截、晚到回调拒绝、自动清理或残留核验未通过；需先修复隔离边界与清理路径，再重新验证。",
        ),
        "ASYNC_TERMINAL_OR_BACKLOG_BOTTLENECK" => lang.t(
            "Async tasks failed/timed out or did not drain to zero; bottleneck lies in background workers, write-lock contention, or queue backlog.",
            "异步任务终态失败、超时或停压后未能在排空窗口内归零，瓶颈位于后台消费处理能力、写锁争用或任务队列积压。",
        ),
        "EXTERNAL_IO_OR_DOWNSTREAM_RPC_BOTTLENECK" => lang.t(
            "Container CPU/throttling, host node, JVM GC, locks, and HikariCP DB pool are all healthy while threads wait; strongly points to blocking external RPC/HTTP calls.",
            "已排除容器 CPU/限流、宿主机、JVM GC、线程锁与 HikariCP 数据库连接池排队，且线程处于 waiting/timed-waiting；强烈指向应用内部发起的下游外部 RPC/HTTP 调用阻塞。",
        ),
        "NON_CPU_TTFB_BOTTLENECK" => lang.t(
            "Generator, connect/TLS, Pod CPU/memory/CFS, and host node are all cleared while TTFB dominates; do not blindly scale Pods—inspect DB pools, threads, or downstream queries first.",
            "已排除发压端、建连/TLS、容器 CPU/内存/限流与宿主机抢占，TTFB 占主导；不建议盲目扩容 Pod，优先排查应用连接池/线程阻塞或数据库/下游慢查询。",
        ),
        "INTERNAL_CONTENTION_OR_LOGIC_DEFECT" => lang.t(
            "Generator is healthy and container resources are not saturated, yet business or latency thresholds breached; likely internal contention, logic defect, or unobserved dependency.",
            "发压端未见失真且服务端资源未触顶，但业务或延迟未达标，可能源于应用内锁/连接池争用、业务缺陷或未观测依赖。",
        ),
        _ => "",
    }
}

pub fn hyp_chain_hop_summary(
    svc: &str,
    kind: &str,
    p95_txt: &str,
    share_pct: &str,
    errors: i64,
    retries: i64,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => format!(
            "Multi-service chain bottleneck centers on {svc} ({kind} stage, P95 {p95_txt} ms, {share_pct} of E2E, {errors} errors, {retries} total chain retries)."
        ),
        Lang::Zh => format!(
            "多服务全链路瓶颈聚焦在 {svc}（{kind} 阶段，P95 {p95_txt} ms，占端到端耗时 {share_pct}，错误 {errors} 次，全链路重试 {retries} 次）。"
        ),
    }
}

pub fn hyp_chain_retry_storm_summary(
    services: &str,
    retries: i64,
    traces: u64,
    timeouts: i64,
    backpressure: i64,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => format!(
            "Cross-service retry storm detected around {services}: {retries} retries across {traces} traces with {timeouts} hop timeouts and {backpressure} backpressure rejections amplifying load."
        ),
        Lang::Zh => format!(
            "在 {services} 附近检测到跨服务重试风暴：{traces} 条链路累计重试 {retries} 次，伴随 {timeouts} 次下游超时与 {backpressure} 次背压拒绝，进一步放大了系统负载。"
        ),
    }
}

pub fn hyp_missing_evidence(key: &str, lang: Lang) -> &'static str {
    match key {
        "gen_headroom" => lang.t(
            "Load generator CPU/memory headroom samples",
            "压测机 CPU/内存余量样本",
        ),
        "cpu_limit_threads" => lang.t(
            "CPU limit vs. application thread pool configuration",
            "CPU limit 与应用线程数配置核对",
        ),
        "node_steal" => lang.t(
            "Node CPU steal & co-located high-load Pods",
            "节点级 CPU steal 与同节点高负载 Pod 清单",
        ),
        "db_slow_query" => lang.t(
            "Database slow queries & max pool size config",
            "数据库慢查询与连接池最大连接数配置",
        ),
        "gc_logs" => lang.t("Heap allocation rate & GC logs", "堆内存分配速率与 GC 日志"),
        "jstack" => lang.t(
            "Thread dumps (jstack) to identify lock holders",
            "线程堆栈（jstack）定位锁持有点",
        ),
        "ingress_upstream" => lang.t(
            "Ingress upstream timing & connection queue metrics",
            "Ingress 控制器上游耗时与连接排队指标",
        ),
        "keepalive_cfg" => lang.t(
            "Ingress/gateway Keep-Alive connection reuse settings",
            "Ingress 与网关连接复用配置",
        ),
        "dep_logs" => lang.t(
            "Downstream call logs or traces during error buckets",
            "按错误时间桶核对下游调用日志或链路追踪",
        ),
        "mock_fixture_logs" => lang.t(
            "Mock Pod GC/heap logs, request journal settings, and worker thread/connection limits",
            "Mock Pod 的 GC/堆内存日志、请求日志留存配置及工作线程/连接上限",
        ),
        "cpu_mem_profile" => lang.t(
            "CPU/memory flamegraph profiling data",
            "热点 CPU/内存剖析数据",
        ),
        "worker_logs" => lang.t(
            "Async worker logs, DLQ, and DB write-lock metrics",
            "后台 Worker 消费日志、死信队列与数据库写锁指标",
        ),
        "downstream_tracing" => lang.t(
            "External downstream call latency logs or distributed tracing",
            "下游外部服务的调用耗时日志或链路追踪（Tracing）",
        ),
        "app_slow_logs" => lang.t(
            "Application slow-query logs, pool metrics, and tracing",
            "应用慢查询日志、连接池指标与链路追踪",
        ),
        "dep_window" => lang.t(
            "Aligned downstream dependency time-series",
            "下游依赖同一时间窗观测数据",
        ),
        "app_err_queue" => lang.t(
            "Application error logs and internal queue/pool metrics",
            "应用错误日志与内部队列/连接池指标",
        ),
        "app_err_lock" => lang.t(
            "Application error logs and internal lock/pool metrics",
            "应用错误日志与内部锁/连接池指标",
        ),
        _ => "",
    }
}

pub fn hyp_missing_caps(caps: &[String], lang: Lang) -> String {
    match lang {
        Lang::En => format!("Cluster Prometheus missing: {}", caps.join(", ")),
        Lang::Zh => format!("集群 Prometheus 尚未接入: {}", caps.join(", ")),
    }
}

pub fn hyp_mock_svc_missing(svc: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Service is currently mocked ({svc})"),
        Lang::Zh => format!("该服务当前为模拟边界 ({svc})"),
    }
}

pub fn retest_reason(action: &str, lang: Lang) -> &'static str {
    match action {
        "raise_max_concurrency_and_replan" => lang.t(
            "Eliminate dropped iterations and arrival distortion caused by hitting max_concurrency.",
            "排除并发上限卡死导致的掉迭代与到达率失真。",
        ),
        "relieve_load_generator_headroom" => lang.t(
            "Generator overload distorted sampling; reduce host interference or use a higher-headroom generator and retest.",
            "压测机过载导致采样失真，需降低宿主干扰或更换余量充足的发压机后重测。",
        ),
        "relieve_mock_dependency_fixture" => lang.t(
            "Sandbox mock dependency overload distorted test latency/errors; disable unbounded mock request retention, raise mock threads/quotas, verify mock health, and rerun.",
            "沙盒 Mock 依赖过载导致压测延迟与错误失真；请关闭无界请求日志留存、调整 Mock 线程数或容器配额，确认 Mock 自身健康后再同档复测。",
        ),
        "verify_steady_arrival_pacing" => lang.t(
            "Inspect latency spikes or generator pauses in slow buckets and confirm steady arrival pacing before claiming capacity.",
            "核查掉速时间桶对应的延迟尖峰或发压机暂停，确认稳态到达率稳定后再评估容量。",
        ),
        "collect_service_range_metrics" => lang.t(
            "Collect an L0 range time-series (e.g. Prometheus range) aligned with this load window; never substitute a snapshot.",
            "补齐与本次压测主窗对齐的 L0 区间时序（如 Prometheus range），不可用单次快照替代。",
        ),
        "increase_service_sampling_coverage" => lang.t(
            "Use a finer scrape/query step or longer steady duration so the load window has complete coverage above the minimum point threshold.",
            "缩短服务端采集步长或延长稳态压测时长，确保主窗内覆盖完整且不少于最小有效点数。",
        ),
        "attach_dependency_series" => lang.t(
            "Attach sanitized time-series for key downstream dependencies on the next run to rule out hidden bottlenecks.",
            "在下次复测时补齐关键下游依赖的脱敏时间窗观测，以排除隐藏瓶颈。",
        ),
        "inspect_business_assertion_failures" => lang.t(
            "Inspect failing responses in the highest business-failure buckets, fix root causes, and retest with identical assertions.",
            "按业务失败最密集的秒级时间桶核对业务响应退化与依赖错误，修复后用相同断言集复测。",
        ),
        "inspect_async_terminal_failures" => lang.t(
            "HTTP submit requests succeeded, but background async tasks failed or timed out before reaching a terminal state; inspect worker logs, DB write locks/deadlocks, and async downstream errors.",
            "HTTP 提交接口本身全部受理成功，失败集中在后台异步任务超时或进入失败终态；优先排查后台 Worker 日志、数据库写锁/死锁冲突与异步下游异常。",
        ),
        "step_up_next_load_tier" => lang.t(
            "Current tier established a stable lower bound; keep revision, replicas, assertions, and sampling step fixed and step up arrival rate after plan review.",
            "当前档位已确立稳定下界，可固定修订版本、副本数、断言与采集步长，经计划审查后逐级提高到达率复测。",
        ),
        "rerun_complete_steady_window" => lang.t(
            "Rerun with complete execution time-series and steady window before diagnosing.",
            "补齐完整执行时序与稳态窗后重新诊断。",
        ),
        _ => "",
    }
}

pub fn bound_scope_msg(is_l3: bool, is_l2: bool, scenario: &str, lang: Lang) -> String {
    match (is_l3, is_l2, lang) {
        (true, _, Lang::En) => format!(
            "Covers tested multi-service chain scenario '{scenario}' only; does not guarantee uncovered paths or production-scale parity."
        ),
        (true, _, Lang::Zh) => format!(
            "仅覆盖受测多服务全链路场景 {scenario}，不承诺未覆盖分支或生产规模等价达标。"
        ),
        (false, true, Lang::En) => format!(
            "Covers tested isolated write scenario '{scenario}' only; does not guarantee higher load or untested paths."
        ),
        (false, true, Lang::Zh) => format!(
            "仅覆盖受测隔离写入场景 {scenario}，不承诺更高负载或未验证路径达标。"
        ),
        (false, false, Lang::En) => format!(
            "Covers tested read-only scenario '{scenario}' only; does not guarantee higher load or write/mixed traffic."
        ),
        (false, false, Lang::Zh) => format!(
            "仅覆盖受测只读场景 {scenario}，不承诺更高负载或写入/混合场景达标。"
        ),
    }
}

pub fn bound_boundary(key: &str, arg: &str, lang: Lang) -> String {
    match (key, lang) {
        ("l2_mock", Lang::En) => format!("Isolation contract includes mocked downstream ({arg}); mocked capacity cannot be extrapolated to production."),
        ("l2_mock", Lang::Zh) => format!("隔离声明包含模拟下游（{arg}），模拟下游的容量不能外推到真实生产。"),
        ("l3_mock", Lang::En) => format!("Chain still includes mocked services ({arg}); those hops cannot be extrapolated."),
        ("l3_mock", Lang::Zh) => format!("全链路仍含模拟服务（{arg}），该段承载力不可外推。"),
        ("l3_diffs", Lang::En) => format!("Environment differences vs. production: {arg}"),
        ("l3_diffs", Lang::Zh) => format!("与生产环境差异：{arg}"),
        ("no_p95_cap", Lang::En) => "Criteria did not constrain a P95 latency ceiling.".into(),
        ("no_p95_cap", Lang::Zh) => "本次验收标准未约束 P95 延迟上限。".into(),
        ("deps_unobs", Lang::En) => "Downstream dependencies were unobserved; hidden dependency bottlenecks are not ruled out.".into(),
        ("deps_unobs", Lang::Zh) => "未观测下游依赖，未排除依赖侧隐藏瓶颈。".into(),
        ("deps_mocked", Lang::En) => "Mocked dependencies present; conclusions cannot be extrapolated to real downstream capacity.".into(),
        ("deps_mocked", Lang::Zh) => "包含模拟依赖，结论不可外推到真实下游容量。".into(),
        ("no_recovery", Lang::En) => "Post-load recovery window was not observed.".into(),
        ("no_recovery", Lang::Zh) => "未观测停压后恢复窗。".into(),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------------
// Regression Comparability & Verdict Texts
// ---------------------------------------------------------------------------

pub fn reg_finding_msg(code: &str, extra: &str, lang: Lang) -> String {
    match code {
        "SERVICE_MISMATCH" => lang.t("Baseline and candidate service names differ; not directly comparable.", "基线与候选服务名不一致，不可直接对比。").into(),
        "ENVIRONMENT_MISMATCH" => lang.t("Baseline and candidate environments differ; not directly comparable.", "基线与候选环境不一致，不可直接对比。").into(),
        "SCENARIO_MISMATCH" => lang.t("Baseline and candidate scenarios differ; not directly comparable.", "基线与候选测试场景不一致，不可直接对比。").into(),
        "LOAD_MODEL_MISMATCH" => lang.t("Planned load models (rate, steps, duration, concurrency, weights, or topology) differ.", "计划负载模型（速率、步数、时长或并发上限）不一致。").into(),
        "REVISION_MISMATCH_FOR_SCALING" => lang.t("Scaling audit requires the same service revision on baseline and candidate runs so replica scaling is isolated from code changes.", "多副本扩展审计要求基线与候选使用同一服务版本，避免把代码变更与扩容效果混淆。").into(),
        "SCALING_REPLICAS_NOT_INCREASED" => lang.t("Scaling audit requires candidate replica count to exceed baseline replica count (e.g. 1 -> 2 -> N).", "多副本扩展审计要求候选副本数高于基线副本数（如 1 -> 2 -> N）。").into(),
        "PER_REPLICA_QUOTA_MISMATCH" => match lang {
            Lang::En => format!("Per-replica {extra} quota differs between baseline and candidate; keep per-Pod limits identical for scaling audits."),
            Lang::Zh => format!("基线与候选的单副本 {extra} 配额不一致；扩展性审计须保持单 Pod 配额相同。"),
        },
        "SCALING_LINEAR_RETEST" => lang.t("Multi-replica scaling efficiency met linear bounds (>=85%) with no detected shared contention; record the verified multi-replica envelope.", "多副本扩展效率达到线性区间（>=85%）且未检出共享争用，可记录已验证的多副本承载区间。").into(),
        "SCALING_SUBLINEAR_RETEST" => lang.t("Sub-linear scaling or multi-replica concurrency contention detected; inspect shared DB row locks, distributed locks, or unleased pollers before scaling further.", "检出亚线性扩展或多副本并发争用；继续扩容前请先排查共享数据库行锁、分布式锁或无租约定时轮询竞态。").into(),
        "MEASUREMENT_NOT_COMPARABLE" => lang.t("At least one run is invalid_measurement or inconclusive; regression verdict refused.", "至少一方为测量失真或证据不足，拒绝直接判定回归。").into(),
        "ARRIVAL_RATE_DRIFT" => lang.t("Actual steady arrival rate drifted beyond tolerance; load conditions are not comparable.", "两侧实际稳态到达速率偏差超过容忍上限，负载条件不可比。").into(),
        "CRITERIA_LATENCY_ASYMMETRIC" => lang.t("Only one side configured a P95 latency acceptance cap.", "仅单侧设置了 P95 延迟验收上限。").into(),
        "SAME_REVISION" => lang.t("Baseline and candidate share the same revision; reflects repeatability/variance rather than a release change.", "基线与候选为同一修订版本，本次对比反映重复性或环境波动而非跨版本发布变化。").into(),
        "REPLICA_COUNT_MISMATCH" => lang.t("Replica counts differ between baseline and candidate; not comparable.", "基线与候选副本数不一致，不可直接判定性能回归。").into(),
        "QUOTA_ASYMMETRIC" => match lang {
            Lang::En => format!("Only one side provided a service {extra} limit; quota parity unverified."),
            Lang::Zh => format!("仅单侧提供了服务端 {extra} 限额，配额可比性未证实。"),
        },
        "QUOTA_MISMATCH" => match lang {
            Lang::En => format!("Service total {extra} limit differs between baseline and candidate."),
            Lang::Zh => format!("服务端 {extra} 总限额不一致，不可直接对比。"),
        },
        "QUOTA_UNKNOWN" => lang.t("Neither side declared container resource limits; quota parity unverified.", "两侧均未声明容器资源限额，无法核实配额是否一致。").into(),
        "DATA_SCALE_UNVERIFIED_CAVEAT" => lang.t("Neither side declared data_scale (blocking waived via --allow-unverified-scale).", "双方均未声明数据规模（已由 --allow-unverified-scale 显式豁免阻断）。").into(),
        "DATA_SCALE_UNVERIFIED_BLOCK" => lang.t("Neither side declared data_scale; regression verdict blocked by default (provide run metadata or pass --allow-unverified-scale).", "双方均未声明数据规模，默认拒绝直接判定回归（可补充 meta 或显式传入 --allow-unverified-scale）。").into(),
        "DATA_SCALE_ASYMMETRIC" => lang.t("Only one side declared data_scale; dataset parity cannot be verified.", "仅单侧声明了数据规模，无法确认数据集一致。").into(),
        "DATA_SCALE_DATASET_MISMATCH" => lang.t("Baseline and candidate dataset identifiers differ.", "基线与候选数据集标识不一致。").into(),
        "DATA_SCALE_RECORDS_MISMATCH" => lang.t("Baseline and candidate record counts drifted beyond tolerance.", "基线与候选数据记录数差异超过容忍阈值。").into(),
        "SAMPLING_SOURCE_MISMATCH" => lang.t("Service observation sources differ; sampling semantics are not comparable.", "基线与候选服务端观测来源不同，采样口径不可比。").into(),
        "SAMPLING_STEP_MISMATCH" => lang.t("Service sampling step sizes differ; peaks are not directly comparable.", "基线与候选服务端采样步长不同，峰值不可直接对比。").into(),
        "STEADY_TRIM_MISMATCH" => lang.t("Steady-window trim seconds differ between runs.", "稳态窗首尾剔除秒数不一致。").into(),
        "SAMPLING_INCOMPLETE" => lang.t("At least one side has service sampling gaps or overly coarse sampling.", "至少一方存在服务端采样缺口或步长过粗。").into(),
        "RECOVERY_ASYMMETRIC" => lang.t("Only one side observed the post-load recovery window.", "仅单侧观测了停压后恢复窗。").into(),
        "DEPENDENCY_OBSERVATION_ASYMMETRIC" => lang.t("Only one side provided dependency telemetry; dependency parity unverified.", "仅单侧提供了依赖观测，无法确认依赖条件一致。").into(),
        "DEPENDENCIES_UNOBSERVED" => lang.t("Neither side provided downstream dependency telemetry; downstream shifts are not ruled out.", "两侧均未提供下游依赖观测，未排除下游变化影响。").into(),
        "DEPENDENCY_SET_MISMATCH" => lang.t("Observed dependency sets differ between baseline and candidate.", "基线与候选观测的依赖清单不一致。").into(),
        "DEPENDENCY_MODE_MISMATCH" => lang.t("Dependency mode changed (e.g., real vs. mock); regression verdict refused.", "依赖运行模式发生变化（例如 real 与 mock 切换），禁止直接判定回归。").into(),
        "DEPENDENCIES_MOCKED" => lang.t("Both sides include mocked dependencies; comparison does not extrapolate to real downstreams.", "两侧均包含模拟依赖，对比结果不外推至真实下游。").into(),
        "VERDICT_REGRESSED" => lang.t("Baseline verified a capacity lower bound, while candidate breached thresholds.", "基线已确立容量下界，但候选版本突破验收阈值。").into(),
        "VERDICT_IMPROVED" => lang.t("Candidate recovered from threshold_breached to verified_lower_bound.", "候选版本从阈值超标恢复为已验证容量下界。").into(),
        "ALIGN_RETEST" => lang.t("Resolve blocking comparability differences and re-sample before claiming regression or sign-off.", "消除下方阻断性条件差异后重新采样并对比，当前不得据此判定回归或放行。").into(),
        "VERIFY_REG_RETEST" => lang.t("Re-run the candidate under identical 6-dimension conditions to confirm reproducibility and pinpoint the regressing commit.", "保持当前六维条件不变重复执行一次候选版本，排除瞬时抖动并定位退化提交。").into(),
        "NO_REG_RETEST" => lang.t("No regression detected at this tier; archive as version evidence or test the next load tier under identical conditions.", "当前档位未检测到性能回归，可保留本对比作为该版本证据或在同条件下测试更高档位。").into(),
        _ => String::new(),
    }
}

pub fn reg_biz_drop_msg(key: &str, delta_abs: f64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{key} dropped by {delta_abs:.4} vs. baseline."),
        Lang::Zh => format!("{key} 相对基线下降 {delta_abs:.4}。"),
    }
}

pub fn reg_biz_imp_msg(key: &str, delta: f64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{key} improved by {delta:.4} vs. baseline."),
        Lang::Zh => format!("{key} 相对基线提升 {delta:.4}。"),
    }
}

pub fn reg_http_err_msg(delta: f64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("HTTP error rate increased by {delta:.4} vs. baseline."),
        Lang::Zh => format!("HTTP 错误率相对基线上升 {delta:.4}。"),
    }
}

pub fn reg_metric_reg_msg(key: &str, rc: f64, delta: f64, unit: &str, lang: Lang) -> String {
    let lbl = delta_label(key, lang);
    match lang {
        Lang::En => format!(
            "{lbl} increased by {:.1}% (+{delta} {unit}), exceeding regression threshold.",
            rc * 100.0
        ),
        Lang::Zh => format!(
            "{lbl}上升 {:.1}% (+{delta} {unit})，超过回归阈值。",
            rc * 100.0
        ),
    }
}

pub fn reg_metric_imp_msg(key: &str, rc: f64, lang: Lang) -> String {
    let lbl = delta_label(key, lang);
    match lang {
        Lang::En => format!("{lbl} decreased by {:.1}%.", rc.abs() * 100.0),
        Lang::Zh => format!("{lbl}下降 {:.1}%。", rc.abs() * 100.0),
    }
}

// ---------------------------------------------------------------------------
// Diagnosis & Comparison Markdown Labels
// ---------------------------------------------------------------------------

pub fn diag_level_label(level: &str, lang: Lang) -> &'static str {
    match level {
        "L2" => lang.t(
            "L2 Isolated Write & Async Diagnosis",
            "L2 隔离写入与异步诊断",
        ),
        "L3" => lang.t("L3 Full-Chain Diagnosis", "L3 全链路性能诊断"),
        _ => lang.t("L1 Performance Diagnosis", "L1 性能诊断"),
    }
}

pub fn diag_title_mid(level: &str, lang: Lang) -> &'static str {
    match level {
        "L2" => lang.t("L2 Diagnosis", "L2 诊断"),
        "L3" => lang.t("L3 Diagnosis", "L3 诊断"),
        _ => lang.t("L1 Diagnosis", "L1 诊断"),
    }
}

pub fn diag_md_title(level: &str, lang: Lang) -> String {
    format!("# LoadCompass {}", diag_level_label(level, lang))
}

pub fn cmp_md_title(level: &str, lang: Lang) -> String {
    format!(
        "# LoadCompass {} {}",
        level,
        lang.t("Regression Comparison", "性能回归对比")
    )
}

pub fn diag_md_str(key: &str, lang: Lang) -> &'static str {
    match key {
        "title" => lang.t(
            "# LoadCompass L1 Performance Diagnosis",
            "# LoadCompass L1 性能诊断",
        ),
        "h_accounting" => lang.t(
            "## Four-Layer Traffic & Success Accounting",
            "## 四层流量与成功口径",
        ),
        "h_bound" => lang.t("## Verified Capacity Lower Bound", "## 已验证容量下界"),
        "bound_none" => lang.t(
            "- Not established (see counterexamples and gaps below).",
            "- 未确立（见下方反例与缺口说明）。",
        ),
        "h_l2" => lang.t(
            "## L2 Isolated Write & Async Lifecycle",
            "## L2 隔离写入与异步生命周期",
        ),
        "h_l3" => lang.t(
            "## L3 Multi-Service Chain Attribution",
            "## L3 多服务全链路瓶颈拆解",
        ),
        "h_layers" => lang.t("## 6-Layer Elimination Matrix", "## 分层排障矩阵"),
        "h_errors" => lang.t(
            "## Transport & HTTP Error Breakdown",
            "## 传输与 HTTP 错误分布",
        ),
        "h_steps" => lang.t(
            "## Per-Endpoint Traffic & Latency Breakdown",
            "## 分接口流量与延迟拆解",
        ),
        "h_traces" => lang.t(
            "## Distributed Trace Span Breakdown",
            "## 分布式链路 Span 拆解",
        ),
        "h_ce" => lang.t("## Counterexamples & Gaps", "## 反例与缺口"),
        "ce_none" => lang.t("- None.", "- 无反例。"),
        "h_hyps" => lang.t("## Attribution Hypotheses", "## 归因假设"),
        "hyps_none" => lang.t(
            "- No bottleneck hypotheses raised.",
            "- 当前无异常瓶颈假设。",
        ),
        "h_retest" => lang.t("## Retest Plan", "## 复测方法"),
        _ => "",
    }
}

pub fn cmp_md_str(key: &str, lang: Lang) -> &'static str {
    match key {
        "title" => lang.t(
            "# LoadCompass Regression Comparison",
            "# LoadCompass 性能回归对比",
        ),
        "h_dims" => lang.t("## 6-Dimension Comparability Gate", "## 六维可比性审查"),
        "h_blocking" => lang.t("### Blocking Differences (Regression Verdict Refused)", "### 阻断项（拒绝直接判定回归）"),
        "h_caveats" => lang.t("### Caveats", "### 边界提示"),
        "h_params" => lang.t("## Experiment Parameter Changes", "## 调参变更对照"),
        "param_hdr" => lang.t(
            "| Parameter | Baseline | Candidate | Change |",
            "| 参数 | 基线 | 候选 | 变更 |",
        ),
        "h_deltas" => lang.t("## Key Metric Deltas", "## 关键指标变化"),
        "not_comp_quote" => lang.t(
            "> Conditions are not comparable; the objective deltas below are informational only and must not be used for regression verdicts.",
            "> 条件不可比，以下客观数值差值仅供参考，不得用于回归判定。",
        ),
        "table_hdr" => lang.t(
            "| Metric | Baseline | Candidate | Delta | Relative | Status |",
            "| 指标 | 基线 | 候选 | 差值 | 相对变化 | 状态 |",
        ),
        "h_regs" => lang.t("## Regressions & Improvements", "## 回归与改善"),
        "h_scaling" => lang.t("## Multi-Replica Scaling Linearity Audit", "## 多副本扩展线性度审计"),
        "no_reg" => lang.t("- No performance regression detected.", "- 未检测到性能回归。"),
        "not_eval" => lang.t("- Conditions not comparable; regression evaluation skipped.", "- 条件不可比，未执行回归判定。"),
        "h_retest" => lang.t("## Recommended Next Steps", "## 下一步复测建议"),
        "reg_prefix" => lang.t("Regression", "回归"),
        "imp_prefix" => lang.t("Improvement", "改善"),
        _ => "",
    }
}

// ---------------------------------------------------------------------------
// HTML Report Localized UI Strings (L0, L1.4-L3 Diagnosis, L1.5 Comparison)
// ---------------------------------------------------------------------------

pub fn rpt(key: &str, lang: Lang) -> &'static str {
    match key {
        // L0
        "l0_title_suffix" => lang.t("Performance Baseline", "性能基线"),
        "l0_no_complete" => lang.t("No complete samples", "无完整样本"),
        "l0_peak_lbl" => lang.t("sampled peak", "采样峰值"),
        "l0_first_peak" => lang.t("First peak", "首次峰值"),
        "l0_valid_pts" => lang.t("Valid pts", "有效点"),
        "l0_dep_heading" => lang.t("Current Deployment · Rev", "当前 Deployment · 修订"),
        "l0_dep_template_col" => lang.t("Container Template", "单容器模板"),
        "l0_dep_hist_note" => lang.t(
            "Current template specs shown for reference; rollouts or scaling may have occurred during the historical window.",
            "当前模板配置仅供对照，历史期间可能发生过发布或扩缩容。",
        ),
        "l0_ep_heading" => lang.t(
            "Read-Only Endpoint Traffic Shares <small>Useful for configuring L1 weighted mixes</small>",
            "只读接口流量占比参考 <small>可用于配置 L1 混合权重</small>",
        ),
        "l0_ep_cols_method" => lang.t("Method", "方法"),
        "l0_ep_cols_route" => lang.t("Route Template", "接口路径模板"),
        "l0_ep_cols_reqs" => lang.t("Observed Requests", "窗内观测请求"),
        "l0_ep_cols_share" => lang.t("Share", "流量占比"),
        "l0_ep_cols_weight" => lang.t("Suggested Weight", "建议权重"),
        "l0_ep_note" => lang.t(
            "Derived from Prometheus HTTP metrics with health/Actuator routes filtered out, for configuring multi-endpoint mix weights.",
            "来自 Prometheus 应用 HTTP 指标，已过滤健康检查与 Actuator 路径，供配置多接口混合权重参考。",
        ),
        "l0_snap_caption" => lang.t(
            "Snapshots are shown per replica without historical peaks, percentiles, or cross-time totals.",
            "快照按副本展示，不计算历史峰值、分位数或跨时间的总量。",
        ),
        "l0_service_heading" => lang.t("Service Aggregate", "服务整体"),
        "l0_cov_hist" => lang.t("all running target replicas matching desired count", "当时运行中且数量与期望吻合的全部目标副本"),
        "l0_cov_range" => lang.t("all specified replicas at the same timestamp", "同一时刻全部指定副本"),
        "l0_hist_note" => lang.t(
            "CPU is 5-minute average cores. Per-replica valid point denominators cover only observed running intervals. Historical limits unknown.",
            "CPU 为 5 分钟平均核数。各副本有效点分母仅含其被观测到运行的时段。历史资源上限未知。",
        ),
        "l0_replicas_heading" => lang.t("Replica Resources", "副本资源"),
        "l0_col_replica" => lang.t("Replica", "副本"),
        "l0_col_time" => lang.t("Time UTC", "时间 UTC"),
        "l0_col_window" => lang.t("Window", "窗口"),
        "l0_col_peak" => lang.t(" Peak", " 峰值"),
        "l0_col_pct_limit" => lang.t("% of Limit", "占上限"),
        "l0_col_valid" => lang.t("Valid Pts", "有效点"),
        "l0_order_pod" => lang.t("sorted by Pod name", "按Pod 名排序"),
        "l0_order_cfg" => lang.t("in config order", "按配置顺序"),
        "l0_footer_note" => lang.t(
            "This report describes observed load only and cannot determine maximum capacity, future replica needs, or quota recommendations.",
            "本报告仅描述已观测负载，无法确定最大容量、未来所需副本数或建议配额。",
        ),
        "run_id_lbl" => lang.t("Run ID", "运行编号"),

        // Diagnosis Hero & Panels
        "diag_hdr_sub" => lang.t("L1 Performance Diagnosis", "L1 性能诊断"),
        "diag_title_mid" => lang.t("L1 Diagnosis", "L1 诊断"),
        "diag_no_win" => lang.t("No complete execution window", "无完整执行时间窗"),
        "diag_q1" => lang.t("1. Can it hold this load?", "1. 当前能不能扛住？"),
        "diag_q2" => lang.t("2. Should we scale Pods?", "2. 要不要扩容 Pod？"),
        "diag_q3" => lang.t("3. What to inspect next?", "3. 下一步先查什么？"),
        "diag_next_bn" => lang.t("Investigate primary bottleneck", "优先排查瓶颈"),
        "diag_next_gap" => lang.t("Collect gaps & retest", "补齐并复测"),
        "diag_hero_ok_kicker" => lang.t("Key Verdict · No Bottleneck Detected", "核心结论 · 未检出性能瓶颈"),
        "diag_hero_ok_hold" => lang.t("Sustained cleanly at this tier", "当前档位可稳定承压"),
        "diag_hero_ok_next" => lang.t("Keep conditions fixed and step up load tier.", "可固定同条件逐步提升压测档位。"),
        "diag_bound_scope" => lang.t("Boundaries:", "适用边界："),
        "diag_inv_kicker" => lang.t("Measurement Validity Blocked", "测量有效性阻断"),
        "diag_inv_title" => lang.t("Load generation distorted; capacity cannot be established", "发压过程失真，无法确立服务容量"),
        "diag_inv_desc" => lang.t("Load generator was saturated/capped or arrival rate fell short; fix client conditions first.", "压测机受限或到达速率未稳定达到计划负载，需先修复发压条件。"),
        "diag_inv_next" => lang.t("Check generator concurrency cap and host headroom before retesting.", "检查发压机并发上限与宿主余量后重测。"),
        "diag_inc_kicker" => lang.t("Observability Evidence Incomplete", "观测证据待补齐"),
        "diag_inc_title" => lang.t("Insufficient evidence to establish capacity lower bound", "当前证据不足，暂无法确立容量下界"),
        "diag_inc_desc" => lang.t("Aligned service time-series or steady window coverage is incomplete.", "关键服务端时序或稳态窗数据不完整，需补齐观测后再判定。"),
        "diag_inc_next" => lang.t("Collect complete aligned service range telemetry and retest.", "补齐服务端完整区间时序后重测。"),
        "diag_breached_val" => lang.t("Breached · Threshold Exceeded", "未达标 · 已突破验收阈值"),
        "diag_inv_hold_val" => lang.t("Unverified · Load Generation Capped", "未确立 · 本次发压受限"),
        "diag_inc_hold_val" => lang.t("Inconclusive · Lower Bound Unverified", "证据不足 · 未确立下界"),

        // Scaling verdict
        "scale_bad_title" => lang.t("Evaluate container resources / limits", "需评估容器资源/配额"),
        "scale_ok_title" => lang.t("Do not blindly scale Pods", "不建议盲目扩容 Pod"),
        "scale_part_title" => lang.t("Do not scale Pods yet", "暂不建议盲目扩容 Pod"),
        "scale_gen_title" => lang.t("Hold scaling decision", "暂不判断扩容"),
        "scale_gen_desc" => lang.t("Generator was limited and service telemetry is incomplete; fix load generator first.", "发压端受限且缺少完整服务端观测，请先修正发压端。"),
        "scale_unk_title" => lang.t("Insufficient evidence to scale", "证据不足，暂不建议扩容"),
        "scale_unk_desc" => lang.t("Aligned Pod resource time-series missing; cannot judge scaling need.", "缺少对齐的 Pod 资源时序数据，无法判断是否需要扩容。"),

        // Breakdown / L2 / L3 / By-step / Layers / KPI / Appendix
        "lat_where_heading" => lang.t("Where Did Latency Go?", "请求耗时去哪了？"),
        "lat_conn_lbl" => lang.t("Connect + TLS", "建连 + TLS"),
        "lat_ttfb_lbl" => lang.t("Server Wait TTFB", "服务端等待 TTFB"),
        "lat_recv_lbl" => lang.t("Transfer", "响应传输"),
        "l3_heading" => lang.t("L3 Multi-Service Chain Attribution", "L3 多服务全链路瓶颈拆解"),
        "l3_bn_badge" => lang.t("● Chain Bottleneck", "● 链路瓶颈"),
        "l3_col_service" => lang.t("Service", "服务"),
        "l3_col_stage" => lang.t("Stage", "阶段"),
        "l3_col_mode" => lang.t("Mode", "模式"),
        "l3_col_hops" => lang.t("Hops", "跳数"),
        "l3_col_p50" => lang.t("P50 / ms", "P50 / ms"),
        "l3_col_p95" => lang.t("P95 / ms", "P95 / ms"),
        "l3_col_share" => lang.t("E2E Share", "端到端占比"),
        "l3_col_errors" => lang.t("Errors", "错误"),
        "l3_empty_hops_text" => lang.t("No hop records collected.", "未采集到逐跳记录。"),
        "l3_late_probe_lbl" => lang.t("Late-callback probe", "晚到回调探针"),
        "l3_m_retries" => lang.t("Retries", "累计重试"),
        "l3_m_dups" => lang.t("Duplicate deliveries", "重复投递"),
        "l3_m_restarts" => lang.t("Consumer restarts", "消费者重启"),
        "l3_m_late_rej" => lang.t("Late callbacks rejected", "晚到回调拒绝"),
        "l3_m_marker_rej" => lang.t("Unmarked rejected", "无标记拒绝"),
        "l2_iso_col_domain" => lang.t("Isolation Domain", "隔离依赖域"),
        "l2_iso_col_mode" => lang.t("Mode", "隔离模式"),
        "l2_fairness_title" => lang.t("Async queue fairness alert: ", "异步队列公平性告警："),
        "err_bd_h_text" => lang.t("Transport & HTTP Error Breakdown", "传输与 HTTP 错误分布"),
        "err_bd_col_code" => lang.t("Error Code", "错误分类"),
        "err_bd_col_count" => lang.t("Count", "次数"),
        "err_bd_col_detail" => lang.t("Sanitized Detail / Hint", "脱敏详情与建议"),
        "step_h_text" => lang.t("Per-Endpoint Traffic & Latency Breakdown", "分接口流量与延迟拆解"),
        "step_col_name" => lang.t("Endpoint Step", "接口步骤"),
        "step_col_reqs" => lang.t("Requests (Share)", "请求数（占比）"),
        "step_col_biz" => lang.t("Biz Success", "业务成功率"),
        "step_col_fail" => lang.t("HTTP Failed", "HTTP 失败"),
        "step_col_ttfb" => lang.t("TTFB P95 / ms", "TTFB P95 / ms"),
        "app_ce_col_code" => lang.t("Code", "编码"),
        "app_ce_col_sev" => lang.t("Severity", "级别"),
        "app_ce_col_desc" => lang.t("Description", "说明"),
        "app_ce_empty_text" => lang.t("No distortion counterexamples or blocking gaps detected.", "未检出失真反例或阻断缺口。"),
        "app_hyp_empty_text" => lang.t("No anomaly bottleneck hypotheses raised.", "当前无异常瓶颈假设。"),
        "app_gaps_none_text" => lang.t("No recorded gaps.", "无记录缺口项。"),
        "kpi_t_arrival" => lang.t("Actual Arrival", "实际到达"),
        "kpi_t_biz" => lang.t("Business & HTTP", "业务与协议成功"),
        "kpi_t_lat" => lang.t("Latency", "请求延迟"),
        "kpi_t_res" => lang.t("Service Resources", "服务端资源"),
        "kpi_u_biz" => lang.t("biz ok", "请求成功"),
        "kpi_u_cpu" => lang.t("cores CPU", "核 CPU"),
        "l3_resil_title" => lang.t("Isolation Resilience & Events", "隔离韧性与事件统计"),
        "l3_disclosure_title" => lang.t("Mock Boundaries & Production Environment Differences:", "模拟边界与生产环境差异披露："),
        "l2_heading" => lang.t("L2 Isolated Write & Async Lifecycle Verification", "L2 隔离写入与异步生命周期核验"),
        "l2_s1" => lang.t("Misrouting Probe", "防误路由探针"),
        "l2_s2" => lang.t("Submit vs. Terminal", "受理 vs 终态完成"),
        "l2_s3" => lang.t("Post-Load Drain", "停压排空（Drain）"),
        "l2_s4" => lang.t("Cleanup & Residue Check", "自动清理与残留核验"),
        "l2_pass" => lang.t("✓ Passed", "✓ 通过"),
        "l2_fail" => lang.t("✗ Failed", "✗ 未通过"),
        "l2_skip" => lang.t("○ Skipped", "○ 未执行"),
        "step_sel_weighted" => lang.t("Weighted mix", "按权重混合发压"),
        "step_sel_seq" => lang.t("Sequential multi-step", "按多步顺序发压"),
        "step_breach" => lang.t("Latency Breached", "延迟超限"),
        "step_slowest" => lang.t("Slowest Step", "最慢接口"),
        "step_biz_bad" => lang.t("Biz Failure", "业务异常"),
        "trace_heading" => lang.t(
            "Distributed Trace Internal Span Breakdown",
            "分布式链路内部 Span 拆解",
        ),
        "trace_col_op" => lang.t("Operation / Span", "操作 / Span 名称"),
        "trace_col_kind" => lang.t("Kind", "类型"),
        "trace_col_calls" => lang.t("Calls / Trace", "单请求调用次数"),
        "trace_col_p50" => lang.t("Single P50 / ms", "单次 P50 / ms"),
        "trace_col_p95" => lang.t("Single P95 / ms", "单次 P95 / ms"),
        "trace_col_total" => lang.t("Avg Total / Trace", "单请求累计耗时"),
        "trace_col_share" => lang.t("Share", "占比"),
        "trace_s_col_id" => lang.t("Trace ID", "Trace ID"),
        "trace_s_col_step" => lang.t("Step", "接口步骤"),
        "trace_s_col_http" => lang.t("HTTP", "状态码"),
        "trace_s_col_total" => lang.t("Total / ms", "总耗时 / ms"),
        "trace_s_col_ttfb" => lang.t("TTFB / ms", "TTFB / ms"),
        "trace_s_col_spans" => lang.t("Spans", "Span 数"),
        "trace_s_col_top" => lang.t("Dominant Span", "最慢内部 Span"),
        "trace_n1_badge" => lang.t("N+1 Suspect", "疑似 N+1"),
        "trace_samples_heading" => lang.t("Slow Request Trace Samples (W3C trace_id)", "慢请求链路样本（W3C trace_id）"),
        "trace_uncollected_note" => lang.t(
            "W3C traceparent headers were injected automatically during load generation. Run `lc traces --execution execution.json ...` and pass `--traces traces.json` to `lc diagnose` to pull SQL and downstream RPC span breakdowns from Tempo, Jaeger, or Zipkin.",
            "发压期间已自动注入 W3C traceparent 请求头并记录慢请求 trace_id。可运行 `lc traces --execution execution.json ...` 拉取 Tempo / Jaeger / Zipkin 链路，并在 `lc diagnose` 中传入 `--traces traces.json` 解锁慢 SQL 与下游 RPC 逐 Span 拆解。",
        ),
        "kpi_heading" => lang.t("Core Measured Metrics", "核心实测指标"),
        "kpi_deps_obs" => lang.t("Observed", "已观测"),
        "kpi_deps_unobs" => lang.t("Unobserved", "未接入"),
        "kpi_rec_yes" => lang.t("Recovered", "已回落"),
        "kpi_rec_no" => lang.t("Not Recovered", "未完全回落"),
        "kpi_rec_unobs" => lang.t("Unobserved", "未观测"),
        "charts_heading" => lang.t(
            "Load Trend (Per-Second QPS & P95 Latency)",
            "压测过程趋势（每秒请求数与 P95 延迟）",
        ),
        "charts_rps" => lang.t("Requests / sec", "每秒请求数"),
        "charts_p95" => lang.t("P95 Latency / sec", "每秒 P95 延迟"),
        "charts_p95_note" => lang.t("Gaps are broken, never zero-filled", "缺样处断开，不补零"),
        "retest_heading" => lang.t("Recommended Actions & Retest Plan", "优化行动与复测建议"),
        "act_badge_priority" => lang.t("Priority", "优先处理"),
        "act_badge_next" => lang.t("Next Step", "建议推进"),
        "act_badge_followup" => lang.t("Follow-up", "复测补齐"),
        "lat_norm_note" => lang.t(
            "Each phase P95 is measured independently; segment percentages are normalized to 100%.",
            "各阶段 P95 独立统计，色条与图例占比已归一化至 100%。",
        ),
        "app_toggle" => lang.t("Click to expand / collapse", "点击展开 / 收起"),
        "app_ce_h" => lang.t("Counterexamples & Gaps", "反例与缺口"),
        "app_hyp_h" => lang.t("All Attribution Hypotheses (Non-Conclusive)", "全部归因假设（非定论）"),
        "diag_footer" => lang.t(
            "Rendered offline from diagnosis.json with zero JavaScript and zero external assets; does not imply scaling multipliers or resource quotas.",
            "本报告由 diagnosis.json 离线渲染，零脚本、零外链，不代表扩容倍数或资源配额建议。",
        ),

        // Comparison HTML
        "cmp_kind_repeat" => lang.t("Same-Revision Repeatability Check", "同版本重复对比"),
        "cmp_kind_cross" => lang.t("Cross-Revision Regression Comparison", "跨版本回归对比"),
        "cmp_kind_scaling" => lang.t("Multi-Replica Scaling Linearity Audit", "多副本扩展线性度审计"),
        "cmp_title_mid" => lang.t("Regression Comparison", "性能回归对比"),
        "cmp_banner_nc" => lang.t("Conditions are not comparable; regression verdict refused.", "条件不可比，拒绝直接判定性能回归。"),
        "cmp_banner_reg" => lang.t("Performance regression detected under comparable conditions:", "可比条件下检测到性能退化："),
        "cmp_banner_ok" => lang.t("All 6 comparability dimensions passed; no performance regression detected.", "六维可比性核验通过，未检测到性能回归。"),
        "cmp_banner_scale_ok" => lang.t("Multi-replica scaling passed linearity bounds (>=85%) with no concurrency contention signals.", "多副本扩展通过线性度门禁（>=85%），未检出多副本并发争用信号。"),
        "cmp_banner_scale_bad" => lang.t("Sub-linear scaling or multi-replica concurrency contention detected:", "检测到亚线性扩展或多副本并发争用信号："),
        "cmp_caveat_hdr" => lang.t("Conclusion Caveats:", "结论边界提示："),
        "cmp_dim_h" => lang.t("6-Dimension Comparability Gate", "六维可比性审查"),
        "cmp_dim_col_dim" => lang.t("Dimension", "维度"),
        "cmp_dim_col_status" => lang.t("Status", "状态"),
        "cmp_dim_col_base" => lang.t("Baseline", "基线"),
        "cmp_dim_col_cand" => lang.t("Candidate", "候选"),
        "cmp_dim_col_notes" => lang.t("Notes", "核验说明"),
        "cmp_param_col_key" => lang.t("Parameter", "参数名"),
        "cmp_param_col_change" => lang.t("Change", "变更状态"),
        "cmp_delta_col_metric" => lang.t("Metric", "指标"),
        "cmp_delta_col_delta" => lang.t("Delta", "差值"),
        "cmp_delta_col_rel" => lang.t("Relative", "相对变化"),
        "cmp_scale_h" => lang.t("Multi-Replica Scaling Linearity", "多副本水平扩展线性度"),
        "cmp_scale_col_reps" => lang.t("Replicas", "副本变化"),
        "cmp_scale_col_ratio" => lang.t("Replica Ratio", "副本倍数"),
        "cmp_scale_col_gain" => lang.t("Throughput Gain", "吞吐增益"),
        "cmp_scale_col_eff" => lang.t("Scaling Efficiency", "扩展效率"),
        "cmp_scale_col_p95" => lang.t("P95 Amplification", "P95 放大倍数"),
        "cmp_scale_col_cpu" => lang.t("Per-Core Efficiency", "单核效率比"),
        "cmp_ref_nc_text" => lang.t("Not comparable; objective deltas below are informational only.", "条件不可比，下表客观差值仅供参考，不得用于回归判定。"),
        "cmp_ref_ok_text" => lang.t("Regression thresholds are evaluated only when all 6 dimensions are comparable.", "仅在六维条件可比时执行阈值判定。"),
        "cmp_imp_empty_text" => lang.t("No significant improvements detected.", "无显著改善项。"),
        "cmp_dim_match" => lang.t("Match", "一致"),
        "cmp_param_h" => lang.t("Experiment Parameter Changes", "调参变更对照"),
        "param_changed" => lang.t("Changed", "已变更"),
        "param_added" => lang.t("Added", "新增"),
        "param_removed" => lang.t("Removed", "移除"),
        "param_unchanged" => lang.t("Unchanged", "未变"),
        "diag_params_h" => lang.t("Experiment Parameter Snapshot", "本次压测关键参数快照"),
        "diag_tuning_h" => lang.t(
            "Parameter & Mechanism Tuning Levers",
            "机制与参数调优建议",
        ),
        "diag_tuning_sub" => lang.t(
            "Framework-agnostic tuning levers inferred from load, runtime, and trace evidence; map each lever to your service's own configuration keys.",
            "基于压测、运行时与链路证据推导的通用调优杠杆，请映射到目标服务对应的具体配置项。",
        ),
        "tuning_ev_lbl" => lang.t("Evidence", "实测证据"),
        "tuning_knobs_lbl" => lang.t("Typical config knobs", "常见对应配置"),
        "tuning_guard_lbl" => lang.t("Stop guardrails", "复测护栏"),
        "tuning_target_lbl" => lang.t("Suggested target", "建议目标"),
        "trace_uncollected_toggle" => lang.t("Expand samples & fetch command", "展开样本与拉取命令"),
        "layers_cleared_toggle" => lang.t("Details", "展开明细"),
        "part1_title" => lang.t("Test Overview & Context", "压测基本信息与背景"),
        "part2_title" => lang.t("Results & Bottleneck Analysis", "压测结果与问题定位"),
        "part3_title" => lang.t("Optimization & Retest Plan", "优化与复测建议"),
        "part4_title" => lang.t("Trends & Reference Details", "其它信息与参考附录"),
        "ctx_env_lbl" => lang.t("Environment", "环境"),
        "ctx_status_lbl" => lang.t("Status", "执行状态"),
        "ctx_win_lbl" => lang.t("Window", "时间窗"),
        "ctx_load_lbl" => lang.t("Planned Load", "计划负载"),
        "cmp_delta_h" => lang.t("Key Metric Deltas", "关键指标对比"),
        "cmp_imp_h" => lang.t("Improvements", "改善项"),
        "cmp_retest_h" => lang.t("Retest Recommendations", "复测建议"),
        "cmp_footer" => lang.t(
            "Rendered offline from comparison.json with zero external assets or scripts.",
            "本报告由 comparison.json 离线渲染，无外部依赖或脚本。",
        ),
        _ => "",
    }
}

pub fn rpt_l0_dep_summary(ready: i64, desired: i64, avail: i64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Ready {ready} / Desired {desired} · Available {avail}"),
        Lang::Zh => format!("就绪 {ready} / 期望 {desired}　可用 {avail}"),
    }
}

pub fn rpt_l0_restarts_detail(n: &str, oom_txt: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Total container restarts across selected running replicas: {n}. Replicas with last termination OOMKilled: {oom_txt}."),
        Lang::Zh => format!("所选运行中容器累计重启 {n} 次。最近一次终止记录为 OOMKilled 的副本　{oom_txt}。"),
    }
}

pub fn rpt_l0_range_caption(start_s: &str, end_s: &str, step: i64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{start_s} — {end_s} UTC · {step}s step"),
        Lang::Zh => format!("{start_s} — {end_s} UTC　·　每 {step} 秒一个采样点"),
    }
}

pub fn rpt_l0_agg_note(coverage: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("X-axis spans the full window; Y-axis runs from 0 to peak. Gaps break the line. CPU & memory sum {coverage}. P95 uses valid points (omitted if &lt; 20)."),
        Lang::Zh => format!("横轴为完整观测时段，纵轴从零到各指标采样峰值。缺样处断开，长序列按区间缩绘。CPU 和内存仅合计{coverage}。P95 按有效时间点计算，少于 20 点不展示。"),
    }
}

pub fn rpt_l0_gaps_notice_text(gaps: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Missing or incomplete metrics: {gaps}. Gaps are never zero-filled; true peaks may be higher."),
        Lang::Zh => format!("缺测或不完整的指标　{gaps}。空缺不计为零，实际峰值可能更高。"),
    }
}

pub fn rpt_l0_replicas_sub(env: &str, rev: &str, count: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{env} / {rev} / {count} replica(s)"),
        Lang::Zh => format!("{env}　/　{rev}　/　{count} 个指定副本"),
    }
}

pub fn rpt_l0_limits_note(order: &str, cpu: &str, mem: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Numbered {order}; counts only the target container per Pod. Per-container limits: CPU {cpu} cores, Memory {mem} MiB (percentages omitted if unknown)."),
        Lang::Zh => format!("{order}编号，每个 Pod 仅统计指定容器。每容器 CPU 上限 {cpu} 核，内存上限 {mem} MiB。未提供上限时不计算占比。"),
    }
}

pub struct SubcheckEntry {
    pub cls: &'static str,
    pub symbol: &'static str,
    pub prefix: String,
    pub code: String,
    pub suffix: String,
}

impl SubcheckEntry {
    fn plain(cls: &'static str, symbol: &'static str, text: String) -> Self {
        Self {
            cls,
            symbol,
            prefix: text,
            code: String::new(),
            suffix: String::new(),
        }
    }

    fn coded(
        cls: &'static str,
        symbol: &'static str,
        prefix: impl Into<String>,
        code: impl Into<String>,
        suffix: impl Into<String>,
    ) -> Self {
        Self {
            cls,
            symbol,
            prefix: prefix.into(),
            code: code.into(),
            suffix: suffix.into(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn rpt_subcheck_entries(
    gc: Option<f64>,
    blk: Option<f64>,
    wait: Option<f64>,
    h_act: Option<f64>,
    h_pnd: Option<f64>,
    srv_avg: Option<f64>,
    app_layer_suspect: bool,
    ingress_queued: bool,
    missing: &[&str],
    fmt_pct: fn(Option<f64>) -> String,
    fmt_num: fn(Option<f64>) -> String,
    lang: Lang,
) -> Vec<SubcheckEntry> {
    let mut items = Vec::new();
    if let Some(g) = gc {
        if g >= 0.10 {
            items.push(SubcheckEntry::plain(
                "sub-bad",
                "●",
                match lang {
                    Lang::En => format!("High JVM GC pause ratio: {}", fmt_pct(Some(g))),
                    Lang::Zh => format!("JVM GC 停顿偏高：{}", fmt_pct(Some(g))),
                },
            ));
        } else {
            items.push(SubcheckEntry::plain(
                "sub-ok",
                "✓",
                match lang {
                    Lang::En => format!("JVM GC pause healthy ({})", fmt_pct(Some(g))),
                    Lang::Zh => format!("JVM GC 停顿正常（{}）", fmt_pct(Some(g))),
                },
            ));
        }
    }
    if let Some(b) = blk {
        if b > 0.0 {
            items.push(SubcheckEntry::plain(
                "sub-bad",
                "●",
                match lang {
                    Lang::En => format!(
                        "JVM lock contention: {} BLOCKED thread(s)",
                        fmt_num(Some(b))
                    ),
                    Lang::Zh => format!("JVM 线程锁竞争：{} 个 BLOCKED 线程", fmt_num(Some(b))),
                },
            ));
        } else {
            items.push(SubcheckEntry::plain(
                "sub-ok",
                "✓",
                lang.t(
                    "JVM synchronized locks healthy (0 BLOCKED threads)",
                    "JVM 同步锁正常（0 个 BLOCKED 线程）",
                )
                .to_string(),
            ));
        }
    }
    if h_pnd.is_some() || h_act.is_some() {
        if h_pnd.is_some_and(|p| p > 0.0) {
            items.push(SubcheckEntry::plain(
                "sub-bad",
                "●",
                match lang {
                    Lang::En => format!(
                        "HikariCP pool queueing: {} pending thread(s)",
                        fmt_num(h_pnd)
                    ),
                    Lang::Zh => format!("HikariCP 连接池排队：{} 个等待线程", fmt_num(h_pnd)),
                },
            ));
        } else if h_act.is_some_and(|a| a >= 0.80) {
            items.push(SubcheckEntry::plain(
                "sub-warn",
                "○",
                match lang {
                    Lang::En => format!(
                        "HikariCP DB pool high saturation (active {} · pending {})",
                        fmt_pct(h_act),
                        fmt_num(h_pnd)
                    ),
                    Lang::Zh => format!(
                        "HikariCP 数据库连接池高负载（活跃 {} · 排队 {}）",
                        fmt_pct(h_act),
                        fmt_num(h_pnd)
                    ),
                },
            ));
        } else {
            items.push(SubcheckEntry::plain(
                "sub-ok",
                "✓",
                match lang {
                    Lang::En => format!(
                        "HikariCP DB pool healthy (active {} · pending {})",
                        fmt_pct(h_act),
                        fmt_num(h_pnd)
                    ),
                    Lang::Zh => format!(
                        "HikariCP 数据库连接池充裕（活跃 {} · 排队 {}）",
                        fmt_pct(h_act),
                        fmt_num(h_pnd)
                    ),
                },
            ));
        }
    }
    if let Some(w) = wait {
        let srv_tail = srv_avg.map_or_else(String::new, |v| match lang {
            Lang::En => format!(" · server avg {} ms", fmt_num(Some(v))),
            Lang::Zh => format!(" · 服务端均耗时 {} ms", fmt_num(Some(v))),
        });
        if ingress_queued {
            items.push(SubcheckEntry::plain(
                "sub-warn",
                "○",
                match lang {
                    Lang::En => format!(
                        "Peak waiting threads: {} (pool idle + I/O){srv_tail}; client TTFB is far above server avg — inspect Ingress/gateway first",
                        fmt_num(Some(w))
                    ),
                    Lang::Zh => format!(
                        "等待状态线程峰值：{} 个（含线程池空闲与 I/O）{srv_tail}；服务端均值远低于客户端 TTFB，优先排查 Ingress/网关层",
                        fmt_num(Some(w))
                    ),
                },
            ));
        } else {
            let suffix = if app_layer_suspect && blk == Some(0.0) && h_pnd == Some(0.0) {
                match lang {
                    Lang::En => "; thread counts alone cannot distinguish slow SQL, internal waits, or external calls — use distributed traces to pinpoint",
                    Lang::Zh => "；单凭线程数无法区分慢 SQL、应用内部等待或外部调用，需结合链路追踪定位具体耗时点",
                }
            } else {
                ""
            };
            items.push(SubcheckEntry::plain(
                "sub-warn",
                "○",
                match lang {
                    Lang::En => format!(
                        "Waiting-state thread peak: {} (includes idle pool threads & I/O){srv_tail}{suffix}",
                        fmt_num(Some(w))
                    ),
                    Lang::Zh => format!(
                        "等待态线程峰值：{} 个（含线程池空闲与 I/O 等待）{srv_tail}{suffix}",
                        fmt_num(Some(w))
                    ),
                },
            ));
        }
    }
    if !missing.is_empty() {
        let joined = missing.join(list_sep(lang));
        items.push(SubcheckEntry::plain(
            "sub-warn",
            "○",
            match lang {
                Lang::En => format!("Not instrumented in cluster: {joined}"),
                Lang::Zh => format!("集群尚未接入：{joined}"),
            },
        ));
    }
    items
}

// ---------------------------------------------------------------------------
// Parameterized Report & Markdown Builders (zero Chinese outside i18n.rs)
// ---------------------------------------------------------------------------

pub fn rpt_scale_desc(kind: &str, cpu: &str, mem: &str, thr: &str, lang: Lang) -> String {
    match (kind, lang) {
        ("bad", Lang::En) => format!("Pod shows saturation or throttling (CPU {cpu} · Mem {mem} · CFS {thr})."),
        ("bad", Lang::Zh) => format!("Pod 存在饱和或限流（CPU {cpu} · 内存 {mem} · CFS 限流 {thr}）。"),
        ("ok", Lang::En) => format!("Pod resources are ample (CPU {cpu} · Mem {mem} · CFS {thr}); adding replicas will not remove the primary wait."),
        ("ok", Lang::Zh) => format!("Pod 资源充裕（CPU 仅 {cpu} · 内存 {mem} · CFS 限流 {thr}），扩容无法消除核心等待。"),
        ("part", Lang::En) => format!("Observed Pod points are low (CPU {cpu} · Mem {mem}); inspect app/downstream and collect denser samples first."),
        ("part", Lang::Zh) => format!("已测点位 Pod 负载较低（CPU {cpu} · 内存 {mem}），建议先排查应用/下游并补齐采样点。"),
        _ => String::new(),
    }
}

pub fn rpt_lat_bar_parts(
    p95: &str,
    p50: &str,
    p99: &str,
    max: &str,
    lang: Lang,
) -> (String, String) {
    match lang {
        Lang::En => (
            format!("P95 Total Latency {p95} ms Phase Breakdown"),
            format!("P50 {p50} ms · P99 {p99} ms · Max {max} ms"),
        ),
        Lang::Zh => (
            format!("P95 总延迟 {p95} ms 阶段拆解"),
            format!("P50 {p50} ms · P99 {p99} ms · Max {max} ms"),
        ),
    }
}

pub fn rpt_server_cmp_note_text(
    queued: bool,
    srv_avg: &str,
    ttfb_p50: &str,
    ttfb_p95: &str,
    lang: Lang,
) -> String {
    let client_txt = if !ttfb_p50.is_empty() {
        format!("P50 {ttfb_p50} ms / P95 {ttfb_p95} ms")
    } else {
        format!("P95 {ttfb_p95} ms")
    };
    match (queued, lang) {
        (true, Lang::En) => format!(
            "Internal server average is only {srv_avg} ms, far below client TTFB ({client_txt}) → likely Ingress / gateway queueing."
        ),
        (true, Lang::Zh) => format!(
            "服务端应用内部平均耗时仅 {srv_avg} ms，远低于客户端 TTFB（{client_txt}），耗时主要卡在 Ingress / 网关排队。"
        ),
        (false, Lang::En) => format!(
            "Internal server average {srv_avg} ms vs. client TTFB ({client_txt}) → global Ingress/gateway queueing ruled out; delay occurs inside the app/downstream."
        ),
        (false, Lang::Zh) => format!(
            "服务端应用内部平均耗时 {srv_avg} ms，对比客户端 TTFB（{client_txt}）→ 已排除全局 Ingress/网关排队，延迟发生在应用内部或慢接口下游。"
        ),
    }
}

pub fn rpt_l3_bar_parts(
    e2e_p95: &str,
    total: i64,
    ok: i64,
    fail: i64,
    lang: Lang,
) -> (String, String) {
    match lang {
        Lang::En => (
            format!("Multi-Service E2E P95 Latency Breakdown (E2E P95 {e2e_p95} ms)"),
            format!("{total} correlated traces · {ok} completed · {fail} failed"),
        ),
        Lang::Zh => (
            format!("多服务端到端 P95 耗时分布（E2E P95 {e2e_p95} ms）"),
            format!("关联链路 {total} 条 · 完成 {ok} · 失败 {fail}"),
        ),
    }
}

pub fn rpt_l2_mock_notice_parts(mocks: &str, lang: Lang) -> (String, String) {
    match lang {
        Lang::En => (
            format!("Mocked dependencies ({mocks}): "),
            "mocked downstream capacity cannot be extrapolated to production.".into(),
        ),
        Lang::Zh => (
            format!("隔离声明包含模拟依赖（{mocks}）："),
            "模拟下游的容量表现不能外推到真实生产环境。".into(),
        ),
    }
}

pub fn rpt_warmup_notice_parts(
    converged: bool,
    actual_s: f64,
    reqs: u64,
    lang: Lang,
) -> (&'static str, String, String) {
    match (lang, converged) {
        (Lang::En, true) => (
            "ok",
            "Auto-Warmup Converged: ".into(),
            format!("stabilized in {actual_s:.1}s ({reqs} warmup requests excluded from steady-state window)."),
        ),
        (Lang::En, false) => (
            "warn",
            "Auto-Warmup Cap Reached: ".into(),
            format!("P95 did not fully stabilize within {actual_s:.1}s ({reqs} warmup requests excluded); check for overload or jitter."),
        ),
        (Lang::Zh, true) => (
            "ok",
            "自动稳态预热已收敛：".into(),
            format!("耗时 {actual_s:.1}s 进入稳态（已剔除 {reqs} 次预热请求，仅统计稳态窗口）。"),
        ),
        (Lang::Zh, false) => (
            "warn",
            "自动预热触及上限：".into(),
            format!("在 {actual_s:.1}s 内 P95 未完全收敛（已剔除 {reqs} 次预热请求），请关注目标是否已存在抖动或过载。"),
        ),
    }
}

pub fn rpt_cold_start_notice_parts(
    open_ms: f64,
    steady_ms: f64,
    ratio: f64,
    lang: Lang,
) -> (String, String) {
    match lang {
        Lang::En => (
            "Cold-Start Skew Detected: ".into(),
            format!("opening P95 ({open_ms:.1}ms) was {ratio:.1}x steady P95 ({steady_ms:.1}ms). Enable --warmup (or load.warmup: true) for cleaner steady-state baselines."),
        ),
        Lang::Zh => (
            "检测到冷启动延迟毛刺：".into(),
            format!("起始窗口 P95（{open_ms:.1}ms）为稳态窗口（{steady_ms:.1}ms）的 {ratio:.1} 倍，建议开启 --warmup（或 load.warmup: true）自动剔除预热阶段。"),
        ),
    }
}

pub fn rpt_gaps_list_text(joined: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Recorded gaps: {joined}"),
        Lang::Zh => format!("记录缺口项：{joined}"),
    }
}

pub fn rpt_lat_seg_lbl(kind: &str, pct_val: f64, lang: Lang) -> String {
    match (kind, lang) {
        ("conn", Lang::En) if pct_val >= 14.0 => format!("Connect+TLS {pct_val:.0}%"),
        ("conn", Lang::Zh) if pct_val >= 14.0 => format!("建连+TLS {pct_val:.0}%"),
        ("ttfb", Lang::En) if pct_val >= 18.0 => format!("Server Wait TTFB {pct_val:.1}%"),
        ("ttfb", Lang::Zh) if pct_val >= 18.0 => format!("服务端等待 TTFB {pct_val:.1}%"),
        ("recv", Lang::En) if pct_val >= 12.0 => format!("Transfer {pct_val:.0}%"),
        ("recv", Lang::Zh) if pct_val >= 12.0 => format!("传输 {pct_val:.0}%"),
        _ => String::new(),
    }
}

pub fn rpt_l3_late_probe_txt(
    passed: Option<bool>,
    attempted: bool,
    status: &str,
    lang: Lang,
) -> String {
    match (passed, attempted, lang) {
        (Some(true), _, Lang::En) => format!("Passed (HTTP {status})"),
        (Some(true), _, Lang::Zh) => format!("通过（HTTP {status}）"),
        (_, true, Lang::En) => format!("Failed (HTTP {status})"),
        (_, true, Lang::Zh) => format!("未通过（HTTP {status}）"),
        (_, false, Lang::En) => "Not configured".into(),
        (_, false, Lang::Zh) => "未配置".into(),
    }
}

pub fn rpt_l3_mock_disclosure(mocks: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Services still mocked: {mocks} (capacity cannot be extrapolated to production)."
        ),
        Lang::Zh => format!("仍在模拟的服务边界：{mocks}（其承载力不可外推到生产）。"),
    }
}

pub fn rpt_l2_stage_detail(
    stage: usize,
    ok: Option<bool>,
    a: &str,
    b: &str,
    c: &str,
    d: &str,
    lang: Lang,
) -> String {
    match (stage, ok, lang) {
        (1, Some(true), Lang::En) => {
            format!("Unmarked probe write rejected as expected (HTTP {a}).")
        }
        (1, Some(true), Lang::Zh) => format!("无标记探测写入被预期拒绝（HTTP {a}）。"),
        (1, _, Lang::En) => {
            format!("Unmarked probe write was not rejected (HTTP {a}, expected {b}).")
        }
        (1, _, Lang::Zh) => format!("无标记探测写入未被拒绝（HTTP {a}，预期 {b}）。"),
        (2, _, Lang::En) => format!("Submit {a} (P95 {b} ms) · Terminal {c} (E2E P95 {d} ms)."),
        (2, _, Lang::Zh) => format!("受理 {a}（P95 {b} ms） · 终态完成 {c}（端到端 P95 {d} ms）。"),
        (3, Some(true), Lang::En) => {
            format!("All submitted tasks reached terminal state within the {a}s drain window.")
        }
        (3, Some(true), Lang::Zh) => format!("在 {a}s 排空窗内所有已提交任务均已到达终态。"),
        (3, _, Lang::En) => {
            format!("In-flight tasks did not all converge within the {a}s drain window.")
        }
        (3, _, Lang::Zh) => format!("停压后未在 {a}s 排空窗内全部收敛。"),
        (4, _, Lang::En) => format!("Cleanup HTTP {a} ({b}s) · Residue check remaining: {c}."),
        (4, _, Lang::Zh) => format!("清理状态 HTTP {a}（{b}s） · 残留核验剩余 {c} 条。"),
        _ => String::new(),
    }
}

pub fn worker_limiting_label(res: &str, lang: Lang) -> &'static str {
    match res {
        "db_pool" => lang.t("DB connection pool", "数据库连接池"),
        "cpu" => lang.t("Pod CPU", "容器 CPU"),
        "memory" => lang.t("Pod memory", "容器内存"),
        "locks" => lang.t("thread locks", "应用线程锁"),
        _ => lang.t("unobserved resource ceiling", "未观测资源上限"),
    }
}

pub fn tuning_category_label(cat: &str, lang: Lang) -> &'static str {
    match cat {
        "queue_scheduling" => lang.t("Queue Scheduling & Fairness", "队列调度与公平性"),
        "concurrency_sizing" => lang.t("Concurrency / Worker Pool", "并发度 / 消费槽位"),
        "connection_pool" => lang.t("Connection Pool & Keep-Alive", "连接池与连接复用"),
        "batching_and_caching" => lang.t("Batching, Fan-Out & Caching", "批处理、并行与缓存"),
        "gateway_and_timeout" => lang.t("Gateway Queue & Timeouts", "入口队列与超时"),
        "database_engine" => lang.t("Database Engine & Query Plans", "数据库引擎与 SQL 执行计划"),
        "cache_engine" => lang.t("Cache Engine & Hit Efficiency", "缓存引擎与命中效率"),
        "mq_engine" => lang.t("Message Queue & Consumer Lag", "消息队列与消费积压"),
        "middleware_engine" => lang.t("Middleware Engine Signals", "中间件引擎内部指标"),
        "runtime_and_quota" => lang.t("Container Quota & Runtime", "容器配额与运行时"),
        _ => lang.t("Mechanism Tuning", "机制调优"),
    }
}

pub fn tuning_direction_meta(dir: &str, lang: Lang) -> (&'static str, &'static str) {
    match dir {
        "increase" => (lang.t("Increase", "建议调大"), "warn"),
        "decrease" => (lang.t("Decrease", "建议调小"), "warn"),
        "hold" => (lang.t("Do Not Increase", "暂勿调大"), "bad"),
        _ => (lang.t("Optimize", "建议优化"), "warn"),
    }
}

pub fn tuning_knobs(kind: &str, lang: Lang) -> &'static str {
    match kind {
        "queue_scheduling" => lang.t(
            "Task claim sort key (time-ordered ID / created_at), round-robin scan cursor, priority aging, or shard/partition fairness",
            "异步任务拉取排序键（如时间递增主键 / 创建时间排序）、轮询游标推进、优先级防饥饿老化或分片均衡策略",
        ),
        "async_worker_concurrency" => lang.t(
            "Async worker / consumer concurrency, MQ prefetch count, background thread/virtual-thread semaphore, or bulkhead limit",
            "异步 Worker / 消费并发度、MQ prefetch、后台线程池 / 虚拟线程信号量或 Bulkhead 并发上限",
        ),
        "db_connection_pool" => lang.t(
            "DB connection pool max size / timeout (e.g. HikariCP maximum-pool-size, pgpool), transaction scope, and upstream worker-to-pool ratio",
            "数据库连接池上限与等待超时（如 HikariCP maximum-pool-size / pgpool）、长事务范围及上游 Worker 与连接池配比",
        ),
        "http_keepalive_pool" => lang.t(
            "Client/gateway HTTP Keep-Alive connection pool size, max connections per route, and idle keep-alive timeout",
            "客户端 / 网关 HTTP Keep-Alive 连接池上限、单路由最大连接数及空闲保活超时",
        ),
        "batching_and_caching" => lang.t(
            "JDBC/ORM batch write size, IN-clause batch query size, downstream fan-out parallelism, or short-TTL response caching",
            "JDBC/ORM 批量写大小（batch size）、IN 批量查询合并、下游并行调用或短 TTL 缓存",
        ),
        "gateway_and_timeout" => lang.t(
            "Ingress/API gateway upstream connection pool, rate-limit burst quota, keep-alive, and upstream read/connect timeouts",
            "Ingress / 网关上游连接池、限流突发配额、Keep-Alive 与上游读写超时",
        ),
        "cpu_cfs_quota" => lang.t(
            "Container CPU limit (Kubernetes limits.cpu), runtime parallelism (e.g. GOMAXPROCS / GC threads), and burst smoothing",
            "容器 CPU Limit（Kubernetes limits.cpu）、运行时并行度（如 GOMAXPROCS / GC 线程数）与突发并发平滑",
        ),
        "container_capacity_quota" => lang.t(
            "Container CPU/memory limits, horizontal replica count, and CPU/allocation hotspots",
            "容器 CPU / 内存 Limit、水平副本数以及热点计算 / 内存分配优化",
        ),
        "db_engine_and_query" => lang.t(
            "SQL indexes & query plans (EXPLAIN / remove unnecessary JOIN or ORDER BY filesorts), table statistics (ANALYZE), short transactions, DB buffer/tmp memory, and disk IOPS / WAL fsync durability settings",
            "SQL 索引与执行计划（EXPLAIN / 消除冗余 JOIN 或 ORDER BY 落盘排序）、表统计信息（ANALYZE）、缩短事务持锁窗口、数据库缓冲/临时表内存以及磁盘 IOPS 与刷盘策略",
        ),
        "cache_engine_tuning" => lang.t(
            "Cache maxmemory & eviction policy (allkeys-lru/lfu), key TTL & singleflight/negative caching for miss storms, big-key/SLOWLOG elimination, and client connection pool sizing",
            "缓存 maxmemory 与淘汰策略（allkeys-lru/lfu）、热点键 TTL 与防穿透/防击穿（singleflight / 空值缓存）、大 Key 与 SLOWLOG 治理及连接池配比",
        ),
        "mq_engine_tuning" => lang.t(
            "Consumer group concurrency & prefetch/batch size, partition/queue sharding keys to eliminate skew, handler latency/downstream DB bottlenecks, and broker ISR / retry backoff settings",
            "消费组并发度与 prefetch / 批量拉取大小、分区/队列路由键打散防倾斜、单条消费下游耗时治理以及 Broker 副本同步（ISR）与重试退避策略",
        ),
        "middleware_engine_tuning" => lang.t(
            "Middleware thread-pool/queue limits, heap/cache sizing, shard/index routing, eviction policies, and client connection pool bounds",
            "中间件线程池与队列上限、堆/缓存内存配额、分片/索引路由、淘汰策略及客户端连接池配比",
        ),
        "jvm_gc_tuning" => lang.t(
            "Runtime heap sizing (-Xmx vs container memory limit), GC algorithm / max pause target, and object allocation rate",
            "运行时堆配比（-Xmx 与容器内存上限）、GC 策略与最大停顿目标、热点对象分配速率",
        ),
        _ => "",
    }
}

pub fn tuning_db_pool_high_active_summary(active_pct: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "DB connection pool active ratio peaked at {active_pct} (0 pending so far, but nearing saturation); inspect slow SQL/lock waits and keep worker concurrency within safe pool bounds."
        ),
        Lang::Zh => format!(
            "主窗内数据库连接池活跃率已达 {active_pct}（虽暂未排队，但已逼近上限），高并发下极易触发连接等待；建议优先排查慢 SQL / 事务锁并核对连接池与并发配比。"
        ),
    }
}

pub fn tuning_db_pool_with_dep_summary(
    dep_name: &str,
    active_pct: &str,
    pending: &str,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => format!(
            "App DB pool hit {active_pct} active (pending {pending}), while dependency `{dep_name}` itself is saturated/throttled. Do not blindly raise app pool size until `{dep_name}` bottleneck is relieved."
        ),
        Lang::Zh => format!(
            "应用侧数据库连接池已达 {active_pct}（排队 {pending}），但根因在依赖组件 `{dep_name}` 自身已受限/限流；解除 `{dep_name}` 瓶颈前切勿盲目调大应用连接池。"
        ),
    }
}

pub fn tuning_dep_quota_summary(
    name: &str,
    kind: &str,
    cpu_pct: &str,
    thr_pct: &str,
    mem_pct: &str,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => format!(
            "Dependency `{name}` ({kind}) hit resource saturation or CPU CFS throttling during the load window (CPU {cpu_pct} · CFS throttle {thr_pct} · Mem {mem_pct}), slowing upstream connection release."
        ),
        Lang::Zh => format!(
            "依赖组件 `{name}`（{kind}）在主窗内出现资源饱和或 CPU CFS 限流（CPU 占限额 {cpu_pct} · CFS 限流 {thr_pct} · 内存 {mem_pct}），直接拖慢应用侧请求与连接释放。"
        ),
    }
}

pub fn tuning_dep_quota_guardrail(name: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Align `{name}` resource limits with your target baseline (and confirm CFS throttling < 10%) before tuning app connection pools or concurrency."
        ),
        Lang::Zh => format!(
            "先对齐 `{name}` 的目标基线配额并确认其 CFS 限流降至 10% 以下，再评估应用侧连接池与并发度。"
        ),
    }
}

pub fn tuning_dep_quota_knobs(lang: Lang) -> &'static str {
    lang.t(
        "Dependency Pod CPU/memory limits (or managed DB/cache tier), buffer/cache sizing, and slow-query/index tuning",
        "依赖组件容器 CPU/内存上限（或云数据库/缓存规格）、缓冲池大小与慢查询/索引优化",
    )
}

pub fn hyp_dep_bottleneck_summary(degraded: &[serde_json::Value], lang: Lang) -> String {
    let parts: Vec<String> = degraded
        .iter()
        .map(|d| {
            let name = d["name"].as_str().unwrap_or("dependency");
            let kind = d["kind"].as_str().unwrap_or("dep");
            let mut details = Vec::new();
            if let Some(t) = d["cpu_throttling_peak"].as_f64() {
                if t >= 0.15 {
                    details.push(match lang {
                        Lang::En => format!("CFS throttle {:.1}%", t * 100.0),
                        Lang::Zh => format!("CFS 限流 {:.1}%", t * 100.0),
                    });
                }
            }
            if let Some(c) = d["cpu_limit_ratio_peak"].as_f64() {
                details.push(match lang {
                    Lang::En => format!("CPU {:.1}%", c * 100.0),
                    Lang::Zh => format!("CPU {:.1}%", c * 100.0),
                });
            }
            if let Some(m) = d["memory_limit_ratio_peak"].as_f64() {
                if m >= 0.70 {
                    details.push(match lang {
                        Lang::En => format!("Mem {:.1}%", m * 100.0),
                        Lang::Zh => format!("内存 {:.1}%", m * 100.0),
                    });
                }
            }
            if let Some(e) = d["error_rate_peak"].as_f64() {
                if e > 0.0 {
                    details.push(match lang {
                        Lang::En => format!("err {:.1}%", e * 100.0),
                        Lang::Zh => format!("错误率 {:.1}%", e * 100.0),
                    });
                }
            }
            if details.is_empty() {
                format!("{name} ({kind})")
            } else {
                format!("{name} ({kind}: {})", details.join(" · "))
            }
        })
        .collect();
    let joined = parts.join(list_sep(lang));
    match lang {
        Lang::En => format!(
            "Observed real dependency saturation/throttling during the load window: {joined}. Relieve dependency pressure before tuning app-side concurrency or pools."
        ),
        Lang::Zh => format!(
            "主窗内观测到真实依赖出现资源饱和或限流：{joined}。请优先解除依赖侧瓶颈，再评估应用层并发与连接池。"
        ),
    }
}

pub fn hyp_mock_dep_saturated_summary(degraded: &[serde_json::Value], lang: Lang) -> String {
    let parts: Vec<String> = degraded
        .iter()
        .map(|d| {
            let name = d["name"].as_str().unwrap_or("mock");
            let kind = d["kind"].as_str().unwrap_or("mock");
            let mut details = Vec::new();
            if let Some(t) = d["cpu_throttling_peak"].as_f64() {
                if t >= 0.15 {
                    details.push(match lang {
                        Lang::En => format!("CFS throttle {:.1}%", t * 100.0),
                        Lang::Zh => format!("CFS 限流 {:.1}%", t * 100.0),
                    });
                }
            }
            if let Some(c) = d["cpu_limit_ratio_peak"].as_f64() {
                details.push(match lang {
                    Lang::En => format!("CPU {:.1}%", c * 100.0),
                    Lang::Zh => format!("CPU {:.1}%", c * 100.0),
                });
            }
            if let Some(m) = d["memory_limit_ratio_peak"].as_f64() {
                if m >= 0.70 {
                    details.push(match lang {
                        Lang::En => format!("Mem {:.1}%", m * 100.0),
                        Lang::Zh => format!("内存 {:.1}%", m * 100.0),
                    });
                }
            }
            if let Some(r) = d["restarts_delta"].as_f64() {
                if r > 0.0 {
                    details.push(match lang {
                        Lang::En => format!("restarts {r:.0}"),
                        Lang::Zh => format!("重启 {r:.0} 次"),
                    });
                }
            }
            if let Some(e) = d["error_rate_peak"].as_f64() {
                if e > 0.0 {
                    details.push(match lang {
                        Lang::En => format!("err {:.1}%", e * 100.0),
                        Lang::Zh => format!("错误率 {:.1}%", e * 100.0),
                    });
                }
            }
            if details.is_empty() {
                format!("{name} ({kind})")
            } else {
                format!("{name} ({kind}: {})", details.join(" · "))
            }
        })
        .collect();
    let joined = parts.join(list_sep(lang));
    match lang {
        Lang::En => format!(
            "Sandbox mock fixture overloaded during the load window ({joined}), distorting test results. Relieve mock CPU/memory pressure (e.g. disable unbounded request retention, raise mock threads/limits) before evaluating the target service."
        ),
        Lang::Zh => format!(
            "压测主窗内沙盒 Mock 夹具自身过载（{joined}），导致本次测量失真。请先解除 Mock 的 CPU/内存瓶颈（如关闭无界请求日志留存、调大线程数或容器限额），再评估被测服务真实性能。"
        ),
    }
}

pub fn ce_mock_dep_saturated_msg(degraded: &[serde_json::Value], lang: Lang) -> String {
    let names: Vec<&str> = degraded.iter().filter_map(|d| d["name"].as_str()).collect();
    let joined = names.join(", ");
    match lang {
        Lang::En => format!(
            "Sandbox mock dependency ({joined}) saturated or restarted during load, invalidating target-service capacity conclusions."
        ),
        Lang::Zh => format!(
            "压测沙盒中的 Mock 依赖（{joined}）在主窗内过载、限流或重启，导致被测服务容量结论失真。"
        ),
    }
}

pub struct DepSubcheck<'a> {
    pub name_esc: &'a str,
    pub kind: &'a str,
    pub is_mock: bool,
    pub cpu_pct: &'a str,
    pub thr_pct: &'a str,
    pub mem_pct: &'a str,
    pub degraded: bool,
}

pub fn hyp_db_engine_summary(
    issues: &[serde_json::Value],
    slow_sql_span: Option<&str>,
    lang: Lang,
) -> String {
    let parts: Vec<String> = issues
        .iter()
        .map(|iss| {
            let name = iss["name"].as_str().unwrap_or("db");
            let eng = iss["engine"].as_str().unwrap_or("db");
            let mut details = Vec::new();
            if let Some(v) = iss["disk_tmp_spills_per_sec_peak"].as_f64() {
                if v >= 10.0 {
                    details.push(match lang {
                        Lang::En => format!("disk tmp spills {v:.1}/s"),
                        Lang::Zh => format!("临时表/排序落盘 {v:.1}/s"),
                    });
                }
            }
            if let Some(v) = iss["full_scan_rows_per_sec_peak"].as_f64() {
                if v >= 50_000.0 {
                    details.push(match lang {
                        Lang::En => format!("full-scan rows {v:.0}/s"),
                        Lang::Zh => format!("全表扫描 {v:.0} 行/s"),
                    });
                }
            }
            if let Some(v) = iss["lock_wait_ms_per_sec_peak"].as_f64() {
                if v >= 250.0 {
                    details.push(match lang {
                        Lang::En => format!("lock wait {v:.0} ms/s"),
                        Lang::Zh => format!("锁等待 {v:.0} ms/s"),
                    });
                }
            }
            if let Some(v) = iss["deadlocks_per_sec_peak"].as_f64() {
                if v > 0.0 {
                    details.push(match lang {
                        Lang::En => format!("deadlocks {v:.2}/s"),
                        Lang::Zh => format!("死锁 {v:.2}/s"),
                    });
                }
            }
            if let Some(v) = iss["disk_fsyncs_per_sec_peak"].as_f64() {
                if v >= 200.0 {
                    details.push(match lang {
                        Lang::En => format!("disk fsyncs {v:.0}/s"),
                        Lang::Zh => format!("日志刷盘 {v:.0}/s"),
                    });
                }
            }
            if let Some(v) = iss["host_iowait_peak"].as_f64() {
                if v >= 0.15 {
                    details.push(match lang {
                        Lang::En => format!("host iowait {:.1}%", v * 100.0),
                        Lang::Zh => format!("宿主机 iowait {:.1}%", v * 100.0),
                    });
                }
            }
            if let Some(v) = iss["connections_active_ratio_peak"].as_f64() {
                if v >= 0.85 {
                    details.push(match lang {
                        Lang::En => format!("active conns {:.1}%", v * 100.0),
                        Lang::Zh => format!("活跃连接 {:.1}%", v * 100.0),
                    });
                }
            }
            if details.is_empty() {
                format!("{name} ({eng})")
            } else {
                format!("{name} ({eng}: {})", details.join(" · "))
            }
        })
        .collect();
    let joined = parts.join(list_sep(lang));
    match (slow_sql_span, lang) {
        (Some(sql), Lang::En) => format!(
            "Database engine telemetry detected internal bottlenecks during load: {joined}. Distributed traces point to top DB span `{sql}`; inspect EXPLAIN plans, indexes, lock duration, and disk fsyncs before scaling app Pods or pools."
        ),
        (Some(sql), Lang::Zh) => format!(
            "数据库引擎指标在主窗内检出内部瓶颈：{joined}。结合分布式链路追踪，耗时最高的数据访问 Span 为 `{sql}`；请优先排查 EXPLAIN 执行计划、索引/排序落盘、事务锁持有时长与磁盘刷盘压力，勿盲目扩容应用 Pod 或连接池。"
        ),
        (None, Lang::En) => format!(
            "Database engine telemetry detected internal bottlenecks during load: {joined}. Inspect EXPLAIN plans, missing indexes, temp-table/sort spills, row-lock contention, and disk fsync saturation before scaling app Pods or connection pools."
        ),
        (None, Lang::Zh) => format!(
            "数据库引擎指标在主窗内检出内部瓶颈：{joined}。请优先排查慢 SQL 执行计划（EXPLAIN）、缺失索引、临时表/排序落盘、行锁争用或磁盘刷盘饱和，勿盲目扩容应用 Pod 或连接池。"
        ),
    }
}

pub fn tuning_db_engine_guardrail(slow_sql_span: Option<&str>, lang: Lang) -> String {
    match (slow_sql_span, lang) {
        (Some(sql), Lang::En) => format!(
            "Confirm EXPLAIN on `{sql}` uses an index range/lookup plan with zero disk temp/filesort spills, and keep database durability settings aligned with production before raising app concurrency."
        ),
        (Some(sql), Lang::Zh) => format!(
            "先核验 `{sql}` 的 EXPLAIN 执行计划命中索引且无临时表/排序落盘，并确保数据库刷盘持久化策略与目标生产口径一致，再评估提升应用并发度。"
        ),
        (None, Lang::En) => {
            "Confirm disk temp spills, full-table scan rates, lock waits, and host iowait drop back to healthy bounds under the same load tier before scaling app concurrency or DB pool size."
                .into()
        }
        (None, Lang::Zh) => {
            "先在同档负载下复测确认临时表落盘、全表扫描、锁等待与宿主机 iowait 回落至健康区间，再考虑调大应用并发度或数据库连接池。"
                .into()
        }
    }
}

pub struct DepDbEngineSubcheck<'a> {
    pub name_esc: &'a str,
    pub engine_esc: &'a str,
    pub full_scan: Option<f64>,
    pub tmp_spill: Option<f64>,
    pub lock_ms: Option<f64>,
    pub fsyncs: Option<f64>,
    pub conn_pct: &'a str,
    pub iowait_pct: &'a str,
    pub degraded: bool,
}

pub fn rpt_dep_db_engine_entry(d: &DepDbEngineSubcheck<'_>, lang: Lang) -> SubcheckEntry {
    let mut parts: Vec<String> = Vec::new();
    if let Some(v) = d.tmp_spill {
        parts.push(match lang {
            Lang::En => format!("tmp spills {v:.1}/s"),
            Lang::Zh => format!("临时落盘 {v:.1}/s"),
        });
    }
    if let Some(v) = d.full_scan {
        parts.push(match lang {
            Lang::En => format!("full-scan {v:.0} rows/s"),
            Lang::Zh => format!("全表扫 {v:.0} 行/s"),
        });
    }
    if let Some(v) = d.lock_ms {
        parts.push(match lang {
            Lang::En => format!("lock wait {v:.1} ms/s"),
            Lang::Zh => format!("锁等待 {v:.1} ms/s"),
        });
    }
    if let Some(v) = d.fsyncs {
        parts.push(match lang {
            Lang::En => format!("fsyncs {v:.0}/s"),
            Lang::Zh => format!("刷盘 {v:.0}/s"),
        });
    }
    if d.conn_pct != na_label(lang) {
        parts.push(match lang {
            Lang::En => format!("conns {}", d.conn_pct),
            Lang::Zh => format!("连接 {}", d.conn_pct),
        });
    }
    if d.iowait_pct != na_label(lang) {
        parts.push(match lang {
            Lang::En => format!("host iowait {}", d.iowait_pct),
            Lang::Zh => format!("宿主机 iowait {}", d.iowait_pct),
        });
    }
    let summary = if parts.is_empty() {
        na_label(lang).to_string()
    } else {
        parts.join(" · ")
    };
    match (d.degraded, lang) {
        (true, Lang::En) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "DB engine ",
            d.name_esc,
            format!(" ({}) bottleneck: {summary}", d.engine_esc),
        ),
        (true, Lang::Zh) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "数据库引擎 ",
            d.name_esc,
            format!("（{}）内部瓶颈：{summary}", d.engine_esc),
        ),
        (false, Lang::En) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "DB engine ",
            d.name_esc,
            format!(" ({}) healthy ({summary})", d.engine_esc),
        ),
        (false, Lang::Zh) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "数据库引擎 ",
            d.name_esc,
            format!("（{}）健康（{summary}）", d.engine_esc),
        ),
    }
}

pub fn hyp_cache_engine_summary(issues: &[serde_json::Value], lang: Lang) -> String {
    let parts: Vec<String> = issues
        .iter()
        .map(|iss| {
            let name = iss["name"].as_str().unwrap_or("cache");
            let eng = iss["engine"].as_str().unwrap_or("cache");
            let mut details = Vec::new();
            if let Some(v) = iss["evicted_keys_per_sec_peak"].as_f64() {
                if v >= 1.0 {
                    details.push(match lang {
                        Lang::En => format!("evictions {v:.1}/s"),
                        Lang::Zh => format!("驱逐 {v:.1} 键/s"),
                    });
                }
            }
            if let Some(v) = iss["hit_ratio_min"].as_f64() {
                if v < 0.80 {
                    details.push(match lang {
                        Lang::En => format!("min hit ratio {:.1}%", v * 100.0),
                        Lang::Zh => format!("最低命中率 {:.1}%", v * 100.0),
                    });
                }
            }
            if let Some(v) = iss["memory_used_ratio_peak"].as_f64() {
                if v >= 0.85 {
                    details.push(match lang {
                        Lang::En => format!("memory {:.1}%", v * 100.0),
                        Lang::Zh => format!("内存占用 {:.1}%", v * 100.0),
                    });
                }
            }
            if let Some(v) = iss["mem_fragmentation_ratio_peak"].as_f64() {
                if v >= 2.0 {
                    details.push(match lang {
                        Lang::En => format!("frag ratio {v:.2}x"),
                        Lang::Zh => format!("内存碎片率 {v:.2}x"),
                    });
                }
            }
            if let Some(v) = iss["blocked_clients_peak"].as_f64() {
                if v >= 1.0 {
                    details.push(match lang {
                        Lang::En => format!("blocked clients {v:.0}"),
                        Lang::Zh => format!("阻塞客户端 {v:.0}"),
                    });
                }
            }
            if let Some(v) = iss["connected_clients_ratio_peak"].as_f64() {
                if v >= 0.85 {
                    details.push(match lang {
                        Lang::En => format!("clients {:.1}%", v * 100.0),
                        Lang::Zh => format!("连接占比 {:.1}%", v * 100.0),
                    });
                }
            }
            if details.is_empty() {
                format!("{name} ({eng})")
            } else {
                format!("{name} ({eng}: {})", details.join(" · "))
            }
        })
        .collect();
    let joined = parts.join(list_sep(lang));
    match lang {
        Lang::En => format!(
            "Cache engine telemetry detected internal bottlenecks during load: {joined}. Inspect eviction pressure, maxmemory sizing, cache miss storms, slow commands, and blocking operations before scaling application Pods."
        ),
        Lang::Zh => format!(
            "缓存引擎指标在主窗内检出内部瓶颈：{joined}。请优先排查键驱逐压力、maxmemory 配额、缓存穿透/击穿、慢命令及阻塞操作，勿盲目扩容应用 Pod。"
        ),
    }
}

pub fn tuning_cache_engine_guardrail(lang: Lang) -> String {
    match lang {
        Lang::En => {
            "Verify cache evictions drop to zero, hit ratio stabilizes >= 85%, and memory usage stays below 80% under the same load tier before increasing upstream request rate."
                .into()
        }
        Lang::Zh => {
            "先在同档负载下复测确认缓存驱逐归零、命中率回升至 >= 85% 且内存占用低于 80%，再考虑提升上游发压速率。"
                .into()
        }
    }
}

pub fn hyp_mq_engine_summary(issues: &[serde_json::Value], lang: Lang) -> String {
    let parts: Vec<String> = issues
        .iter()
        .map(|iss| {
            let name = iss["name"].as_str().unwrap_or("mq");
            let eng = iss["engine"].as_str().unwrap_or("mq");
            let mut details = Vec::new();
            if let Some(v) = iss["consumer_lag_delta"].as_f64() {
                if v >= 100.0 {
                    details.push(match lang {
                        Lang::En => format!("lag +{v:.0} in window"),
                        Lang::Zh => format!("主窗积压 +{v:.0}"),
                    });
                }
            }
            if let Some(v) = iss["consumer_lag_peak"].as_f64() {
                if v >= 1000.0 {
                    details.push(match lang {
                        Lang::En => format!("peak lag {v:.0}"),
                        Lang::Zh => format!("峰值积压 {v:.0}"),
                    });
                }
            }
            if let Some(v) = iss["partition_skew_ratio_peak"].as_f64() {
                if v >= 3.0 {
                    details.push(match lang {
                        Lang::En => format!("skew {v:.1}x"),
                        Lang::Zh => format!("分区/队列倾斜 {v:.1}x"),
                    });
                }
            }
            if let Some(v) = iss["unacked_messages_peak"].as_f64() {
                if v >= 500.0 {
                    details.push(match lang {
                        Lang::En => format!("unacked {v:.0}"),
                        Lang::Zh => format!("未确认 {v:.0}"),
                    });
                }
            }
            if let Some(v) = iss["broker_issues_peak"].as_f64() {
                if v >= 1.0 {
                    details.push(match lang {
                        Lang::En => format!("broker issues {v:.1}"),
                        Lang::Zh => format!("Broker 异常/重投 {v:.1}"),
                    });
                }
            }
            if details.is_empty() {
                format!("{name} ({eng})")
            } else {
                format!("{name} ({eng}: {})", details.join(" · "))
            }
        })
        .collect();
    let joined = parts.join(list_sep(lang));
    match lang {
        Lang::En => format!(
            "Message queue telemetry detected backlog or broker bottlenecks during load: {joined}. Inspect consumer concurrency, hot partition/queue skew, slow message handlers, and broker replication/retries before scaling producers."
        ),
        Lang::Zh => format!(
            "消息队列指标在主窗内检出消费积压或 Broker 瓶颈：{joined}。请优先排查消费者并发度、热点分区/队列倾斜、单条消息处理慢点及 Broker 副本/重投递压力，勿盲目提高生产端速率。"
        ),
    }
}

pub fn tuning_mq_engine_guardrail(lang: Lang) -> String {
    match lang {
        Lang::En => {
            "Confirm consumer lag stays flat or drains to zero during steady load and partition skew drops below 2x before raising producer arrival rate."
                .into()
        }
        Lang::Zh => {
            "先在稳态负载下确认消费积压不再净增长并可平稳排空、分区倾斜降至 2x 以下，再提高生产端到达速率。"
                .into()
        }
    }
}

pub struct DepCacheEngineSubcheck<'a> {
    pub name_esc: &'a str,
    pub engine_esc: &'a str,
    pub hit_ratio_min: Option<f64>,
    pub evicted_per_sec: Option<f64>,
    pub mem_pct: &'a str,
    pub frag_ratio: Option<f64>,
    pub blocked_clients: Option<f64>,
    pub degraded: bool,
}

pub fn rpt_dep_cache_engine_entry(d: &DepCacheEngineSubcheck<'_>, lang: Lang) -> SubcheckEntry {
    let mut parts: Vec<String> = Vec::new();
    if let Some(v) = d.hit_ratio_min {
        parts.push(match lang {
            Lang::En => format!("hit {:.1}%", v * 100.0),
            Lang::Zh => format!("命中率 {:.1}%", v * 100.0),
        });
    }
    if let Some(v) = d.evicted_per_sec {
        parts.push(match lang {
            Lang::En => format!("evictions {v:.1}/s"),
            Lang::Zh => format!("驱逐 {v:.1}/s"),
        });
    }
    if d.mem_pct != na_label(lang) {
        parts.push(match lang {
            Lang::En => format!("mem {}", d.mem_pct),
            Lang::Zh => format!("内存 {}", d.mem_pct),
        });
    }
    if let Some(v) = d.frag_ratio {
        parts.push(match lang {
            Lang::En => format!("frag {v:.2}x"),
            Lang::Zh => format!("碎片 {v:.2}x"),
        });
    }
    if let Some(v) = d.blocked_clients {
        parts.push(match lang {
            Lang::En => format!("blocked {v:.0}"),
            Lang::Zh => format!("阻塞 {v:.0}"),
        });
    }
    let summary = if parts.is_empty() {
        na_label(lang).to_string()
    } else {
        parts.join(" · ")
    };
    match (d.degraded, lang) {
        (true, Lang::En) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "Cache engine ",
            d.name_esc,
            format!(" ({}) bottleneck: {summary}", d.engine_esc),
        ),
        (true, Lang::Zh) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "缓存引擎 ",
            d.name_esc,
            format!("（{}）内部瓶颈：{summary}", d.engine_esc),
        ),
        (false, Lang::En) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "Cache engine ",
            d.name_esc,
            format!(" ({}) healthy ({summary})", d.engine_esc),
        ),
        (false, Lang::Zh) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "缓存引擎 ",
            d.name_esc,
            format!("（{}）健康（{summary}）", d.engine_esc),
        ),
    }
}

pub struct DepMqEngineSubcheck<'a> {
    pub name_esc: &'a str,
    pub engine_esc: &'a str,
    pub lag_peak: Option<f64>,
    pub lag_delta: Option<f64>,
    pub skew_ratio: Option<f64>,
    pub unacked_peak: Option<f64>,
    pub broker_issues_peak: Option<f64>,
    pub degraded: bool,
}

pub fn rpt_dep_mq_engine_entry(d: &DepMqEngineSubcheck<'_>, lang: Lang) -> SubcheckEntry {
    let mut parts: Vec<String> = Vec::new();
    if let Some(v) = d.lag_peak {
        parts.push(match lang {
            Lang::En => format!("lag {v:.0}"),
            Lang::Zh => format!("积压 {v:.0}"),
        });
    }
    if let Some(v) = d.lag_delta {
        let sign = if v > 0.0 { "+" } else { "" };
        parts.push(match lang {
            Lang::En => format!("delta {sign}{v:.0}"),
            Lang::Zh => format!("增量 {sign}{v:.0}"),
        });
    }
    if let Some(v) = d.skew_ratio {
        parts.push(match lang {
            Lang::En => format!("skew {v:.1}x"),
            Lang::Zh => format!("倾斜 {v:.1}x"),
        });
    }
    if let Some(v) = d.unacked_peak {
        parts.push(match lang {
            Lang::En => format!("unacked {v:.0}"),
            Lang::Zh => format!("未确认 {v:.0}"),
        });
    }
    if let Some(v) = d.broker_issues_peak {
        parts.push(match lang {
            Lang::En => format!("issues {v:.1}"),
            Lang::Zh => format!("异常 {v:.1}"),
        });
    }
    let summary = if parts.is_empty() {
        na_label(lang).to_string()
    } else {
        parts.join(" · ")
    };
    match (d.degraded, lang) {
        (true, Lang::En) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "MQ engine ",
            d.name_esc,
            format!(" ({}) bottleneck: {summary}", d.engine_esc),
        ),
        (true, Lang::Zh) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "消息队列 ",
            d.name_esc,
            format!("（{}）内部瓶颈：{summary}", d.engine_esc),
        ),
        (false, Lang::En) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "MQ engine ",
            d.name_esc,
            format!(" ({}) healthy ({summary})", d.engine_esc),
        ),
        (false, Lang::Zh) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "消息队列 ",
            d.name_esc,
            format!("（{}）健康（{summary}）", d.engine_esc),
        ),
    }
}

pub fn hyp_signal_profile_summary(kind: &str, issues: &[serde_json::Value], lang: Lang) -> String {
    let parts: Vec<String> = issues
        .iter()
        .map(|iss| {
            let name = iss["name"].as_str().unwrap_or(kind);
            let eng = iss["engine"].as_str().unwrap_or(kind);
            let sigs: Vec<String> = iss["signals"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter(|s| s["breached"].as_bool() == Some(true))
                        .map(|s| {
                            let lbl = s["label"]
                                .as_str()
                                .or_else(|| s["name"].as_str())
                                .unwrap_or("signal");
                            format!("{lbl} {}", crate::signal_profiles::format_signal_value(s))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if sigs.is_empty() {
                format!("{name} ({eng})")
            } else {
                format!("{name} ({eng}: {})", sigs.join(" · "))
            }
        })
        .collect();
    let joined = parts.join(list_sep(lang));
    let first_advice = issues
        .iter()
        .filter_map(|iss| iss["advice"].as_str())
        .map(str::trim)
        .find(|s| !s.is_empty());
    match (kind, first_advice, lang) {
        ("gateway", Some(adv), Lang::En) => format!(
            "Gateway / Ingress telemetry detected bottlenecks during load: {joined}. {adv}"
        ),
        ("gateway", Some(adv), Lang::Zh) => format!(
            "网关 / Ingress 引擎在主窗内检出瓶颈：{joined}。建议参考：{adv}"
        ),
        ("gateway", None, Lang::En) => format!(
            "Gateway / Ingress telemetry detected bottlenecks during load: {joined}. Inspect rate-limit rules, circuit-breaker overflow, and upstream timeouts before scaling backend Pods."
        ),
        ("gateway", None, Lang::Zh) => format!(
            "网关 / Ingress 引擎在主窗内检出瓶颈：{joined}。请优先核查限流规则、上游连接池/熔断溢出与超时配置。"
        ),
        ("runtime", Some(adv), Lang::En) => format!(
            "Application runtime telemetry detected saturation during load: {joined}. {adv}"
        ),
        ("runtime", Some(adv), Lang::Zh) => format!(
            "应用语言运行时在主窗内检出饱和瓶颈：{joined}。建议参考：{adv}"
        ),
        ("runtime", None, Lang::En) => format!(
            "Application runtime telemetry detected saturation during load: {joined}. Inspect GC pauses, event-loop/worker blocking, and runtime queues before scaling."
        ),
        ("runtime", None, Lang::Zh) => format!(
            "应用语言运行时在主窗内检出饱和瓶颈：{joined}。请优先排查 GC 停顿、事件循环/Worker 阻塞与运行时队列积压。"
        ),
        (_, Some(adv), Lang::En) => format!(
            "Middleware engine telemetry detected internal bottlenecks during load: {joined}. {adv}"
        ),
        (_, Some(adv), Lang::Zh) => format!(
            "中间件引擎指标在主窗内检出内部瓶颈：{joined}。建议参考：{adv}"
        ),
        (_, None, Lang::En) => format!(
            "Middleware engine telemetry detected internal bottlenecks during load: {joined}. Inspect engine saturation signals before scaling application Pods."
        ),
        (_, None, Lang::Zh) => format!(
            "中间件引擎指标在主窗内检出内部瓶颈：{joined}。请优先排查受限引擎内部指标，勿盲目扩容应用 Pod。"
        ),
    }
}

pub fn tuning_middleware_profile_guardrail(lang: Lang) -> String {
    match lang {
        Lang::En => {
            "Confirm all breached middleware engine signals return within healthy thresholds under the same load tier before increasing upstream concurrency."
                .into()
        }
        Lang::Zh => {
            "先在同档负载下复测确认所有超阈中间件指标回落至健康区间，再考虑提升上游并发度。"
                .into()
        }
    }
}

pub fn rpt_signal_profile_entry(
    kind: &str,
    name: &str,
    engine: &str,
    summary: &str,
    degraded: bool,
    lang: Lang,
) -> SubcheckEntry {
    match (kind, degraded, lang) {
        ("gateway", true, Lang::En) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "Gateway ",
            name,
            format!(" ({engine}) bottleneck: {summary}"),
        ),
        ("gateway", true, Lang::Zh) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "网关引擎 ",
            name,
            format!("（{engine}）瓶颈：{summary}"),
        ),
        ("gateway", false, Lang::En) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "Gateway ",
            name,
            format!(" ({engine}) healthy ({summary})"),
        ),
        ("gateway", false, Lang::Zh) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "网关引擎 ",
            name,
            format!("（{engine}）健康（{summary}）"),
        ),
        ("runtime", true, Lang::En) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "Runtime ",
            engine,
            format!(" saturation: {summary}"),
        ),
        ("runtime", true, Lang::Zh) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "运行时 ",
            engine,
            format!(" 饱和瓶颈：{summary}"),
        ),
        ("runtime", false, Lang::En) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "Runtime ",
            engine,
            format!(" healthy ({summary})"),
        ),
        ("runtime", false, Lang::Zh) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "运行时 ",
            engine,
            format!(" 健康（{summary}）"),
        ),
        (_, true, Lang::En) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "Middleware ",
            name,
            format!(" ({engine}) bottleneck: {summary}"),
        ),
        (_, true, Lang::Zh) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "中间件引擎 ",
            name,
            format!("（{engine}）内部瓶颈：{summary}"),
        ),
        (_, false, Lang::En) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "Middleware ",
            name,
            format!(" ({engine}) healthy ({summary})"),
        ),
        (_, false, Lang::Zh) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "中间件引擎 ",
            name,
            format!("（{engine}）健康（{summary}）"),
        ),
    }
}

pub fn hyp_cpu_profile_summary(top_fns: &[serde_json::Value], lang: Lang) -> String {
    let parts: Vec<String> = top_fns
        .iter()
        .take(3)
        .filter_map(|f| {
            let name = f["function"].as_str()?;
            let s = f["self_pct"].as_f64().unwrap_or(0.0) * 100.0;
            let c = f["cum_pct"].as_f64().unwrap_or(0.0) * 100.0;
            Some(format!("`{name}` (self {s:.1}%, cum {c:.1}%)"))
        })
        .collect();
    let joined = parts.join(list_sep(lang));
    match lang {
        Lang::En => format!(
            "Read-only CPU profile pinpoints dominant application compute hotspots: {joined}. Optimize these hot functions before adding CPU quota or extra replicas."
        ),
        Lang::Zh => format!(
            "只读 CPU 剖析精准定位到应用纯计算热点函数：{joined}。建议先优化热点路径（序列化/分配/算法），再评估调高 CPU 配额或扩容副本。"
        ),
    }
}

pub fn rpt_cpu_profile_entry(source: &str, top: &str, dominant: bool, lang: Lang) -> SubcheckEntry {
    match (dominant, lang) {
        (true, Lang::En) => SubcheckEntry::plain(
            "sub-bad",
            "●",
            format!("CPU profile ({source}) hotspots: {top}"),
        ),
        (true, Lang::Zh) => SubcheckEntry::plain(
            "sub-bad",
            "●",
            format!("CPU 剖析（{source}）热点函数：{top}"),
        ),
        (false, Lang::En) => SubcheckEntry::plain(
            "sub-ok",
            "✓",
            format!("CPU profile ({source}) attached: {top}"),
        ),
        (false, Lang::Zh) => {
            SubcheckEntry::plain("sub-ok", "✓", format!("已关联 CPU 剖析（{source}）：{top}"))
        }
    }
}

pub fn scaling_signal_msg(code: &str, value: f64, lang: Lang) -> String {
    match (code, lang) {
        ("SUBLINEAR_THROUGHPUT", Lang::En) => format!(
            "Throughput scaling efficiency dropped to {:.1}% (< 85% linear target); shared state or downstream bottlenecks are capping multi-replica gains.",
            value * 100.0
        ),
        ("SUBLINEAR_THROUGHPUT", Lang::Zh) => format!(
            "多副本吞吐扩展效率仅为 {:.1}%（低于 85% 线性标准），共享状态或下游瓶颈制约了水平扩容收益。",
            value * 100.0
        ),
        ("TAIL_LATENCY_AMPLIFICATION", Lang::En) => format!(
            "P95 tail latency amplified {value:.2}x after adding replicas, indicating cross-replica lock/queue contention."
        ),
        ("TAIL_LATENCY_AMPLIFICATION", Lang::Zh) => format!(
            "增加副本后 P95 尾延迟反而放大 {value:.2}x，提示存在跨副本锁竞争或共享队列排队。"
        ),
        ("CONFLICT_OR_ERROR_AMPLIFICATION", Lang::En) => format!(
            "Business failure / error rate rose by {:.2}% on multi-replica run (typical of optimistic-lock conflicts or unleased concurrent workers).",
            value * 100.0
        ),
        ("CONFLICT_OR_ERROR_AMPLIFICATION", Lang::Zh) => format!(
            "多副本下业务失败/错误率抬升 {:.2}%（典型特征：乐观锁冲突、重复消费或无租约并发轮询竞态）。",
            value * 100.0
        ),
        ("DB_LOCK_AMPLIFICATION", Lang::En) => format!(
            "Database lock-wait pressure escalated to {value:.1} ms/s across multiple replicas, indicating shared hot-row lock contention."
        ),
        ("DB_LOCK_AMPLIFICATION", Lang::Zh) => format!(
            "多副本下数据库行锁等待飙升至 {value:.1} ms/s，存在明显共享热点行锁竞争。"
        ),
        ("CPU_EFFICIENCY_DROP", Lang::En) => format!(
            "Throughput per CPU core dropped to {:.1}% of single-replica efficiency, suggesting spin-wait, retry storms, or redundant polling.",
            value * 100.0
        ),
        ("CPU_EFFICIENCY_DROP", Lang::Zh) => format!(
            "单核有效吞吐降至单副本的 {:.1}%，提示存在重试风暴、自旋等待或跨副本重复轮询开销。",
            value * 100.0
        ),
        (_, Lang::En) => format!("Multi-replica scaling contention signal ({code}: {value:.2})."),
        (_, Lang::Zh) => format!("多副本扩展争用信号（{code}: {value:.2}）。"),
    }
}

pub fn rpt_dep_subcheck_entry(d: &DepSubcheck<'_>, lang: Lang) -> SubcheckEntry {
    let DepSubcheck {
        name_esc: name,
        kind,
        is_mock,
        cpu_pct,
        thr_pct,
        mem_pct,
        degraded,
    } = d;
    match (*is_mock, *degraded, lang) {
        (true, true, Lang::En) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "Mock fixture ",
            *name,
            format!(" ({kind} · mock) overloaded (distorts measurement): CPU {cpu_pct} · CFS throttle {thr_pct} · Mem {mem_pct}"),
        ),
        (true, true, Lang::Zh) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "Mock 夹具 ",
            *name,
            format!("（{kind} · mock）过载（导致测量失真）：CPU {cpu_pct} · CFS 限流 {thr_pct} · 内存 {mem_pct}"),
        ),
        (true, false, Lang::En) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "Mock fixture ",
            *name,
            format!(" ({kind} · mock) healthy (CPU {cpu_pct} · CFS {thr_pct} · Mem {mem_pct})"),
        ),
        (true, false, Lang::Zh) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "Mock 夹具 ",
            *name,
            format!("（{kind} · mock）健康（CPU {cpu_pct} · CFS 限流 {thr_pct} · 内存 {mem_pct}）"),
        ),
        (false, true, Lang::En) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "Dependency ",
            *name,
            format!(" ({kind}) bottleneck: CPU {cpu_pct} · CFS throttle {thr_pct} · Mem {mem_pct}"),
        ),
        (false, true, Lang::Zh) => SubcheckEntry::coded(
            "sub-bad",
            "●",
            "依赖 ",
            *name,
            format!("（{kind}）受限：CPU {cpu_pct} · CFS 限流 {thr_pct} · 内存 {mem_pct}"),
        ),
        (false, false, Lang::En) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "Dependency ",
            *name,
            format!(" ({kind}) healthy (CPU {cpu_pct} · CFS {thr_pct} · Mem {mem_pct})"),
        ),
        (false, false, Lang::Zh) => SubcheckEntry::coded(
            "sub-ok",
            "✓",
            "依赖 ",
            *name,
            format!("（{kind}）健康（CPU {cpu_pct} · CFS 限流 {thr_pct} · 内存 {mem_pct}）"),
        ),
    }
}

pub fn tuning_guardrails(kind: &str, lim: &str, lang: Lang) -> String {
    let lim_lbl = worker_limiting_label(lim, lang);
    match (kind, lang) {
        ("queue_scheduling", Lang::En) => {
            "Eliminate FIFO overtaking and early-task starvation first; retest at the same rate before raising worker concurrency or DB pool size.".into()
        }
        ("queue_scheduling", Lang::Zh) => {
            "先消除队列超车与早到任务饥饿，再同档复测验证终态与长尾收口，切勿在调度不公未修复前盲目调大并发或连接池。".into()
        }
        ("async_worker_concurrency", Lang::En) => format!(
            "Watch {lim_lbl}; stop raising concurrency if DB pool pending > 0, DB pool active > 70%, CPU > 75%, or downstream 429/5xx rises."
        ),
        ("async_worker_concurrency", Lang::Zh) => format!(
            "重点盯防 {lim_lbl}；若复测出现 DB 连接池 pending > 0、活跃率 > 70%、CPU > 75% 或下游 429/5xx 上升，立即停止上调。"
        ),
        ("async_worker_hold", Lang::En) => format!(
            "Do not raise worker concurrency until {lim_lbl} utilization drops below 65% with zero queueing/waits."
        ),
        ("async_worker_hold", Lang::Zh) => format!(
            "在 {lim_lbl} 占用回落到 65% 以下且无排队等待之前，禁止调高异步 Worker 并发度。"
        ),
        ("db_connection_pool", Lang::En) => {
            "Fix slow SQL/lock waits before raising max pool size; keep async worker concurrency within 50%–65% of pool size for sync-request headroom and stay within DB max_connections.".into()
        }
        ("db_connection_pool", Lang::Zh) => {
            "先排查慢 SQL 与锁竞争再评估连接池上限；异步并发宜控制在连接池的 50%–65%（为同步请求留余量），且总连接数不超数据库上限。".into()
        }
        ("http_keepalive_pool", Lang::En) => {
            "Retest and confirm connect + TLS P95 share drops below 10% without exhausting ephemeral ports or upstream idle limits.".into()
        }
        ("http_keepalive_pool", Lang::Zh) => {
            "复测核验建连 + TLS P95 占比降至 10% 以下，同时避免上游空闲连接超时早于客户端导致半开连接重置。".into()
        }
        ("batching_and_caching", Lang::En) => {
            "Bound batch size (e.g. 50–500 rows) to avoid oversized transactions/locks and validate cache staleness/memory bounds via `lc compare`.".into()
        }
        ("batching_and_caching", Lang::Zh) => {
            "控制单批大小（避免大事务长锁）与缓存 TTL/内存上限，改动后用 `lc compare` 同条件核验收益。".into()
        }
        ("gateway_and_timeout", Lang::En) => {
            "Verify Ingress/gateway upstream latency matches app server_http_avg_ms before scaling application Pods.".into()
        }
        ("gateway_and_timeout", Lang::Zh) => {
            "先核验网关转发耗时回落至接近应用内部处理耗时，再决定是否扩容应用 Pod。".into()
        }
        ("cpu_cfs_quota", Lang::En) => {
            "When host CPU has headroom, relax limits.cpu first (often without raising requests.cpu); retest to confirm CFS throttling drops below 10%.".into()
        }
        ("cpu_cfs_quota", Lang::Zh) => {
            "宿主机 CPU 充裕时可优先放宽 limits.cpu（通常无需同步调大 requests.cpu）；同条件复测确认 CFS 限流降至 10% 以下。".into()
        }
        ("container_capacity_quota", Lang::En) => {
            "Confirm container CPU/memory stays below 75% with zero OOM/restarts on retest.".into()
        }
        ("container_capacity_quota", Lang::Zh) => {
            "复测确认容器 CPU/内存峰值控制在 75% 以下且无 OOM/重启。".into()
        }
        ("jvm_gc_tuning", Lang::En) => {
            "Confirm GC pause ratio drops below 5% while retaining >= 25% container memory headroom above max heap.".into()
        }
        ("jvm_gc_tuning", Lang::Zh) => {
            "复测确认 GC 停顿占比降至 5% 以下，且堆上限相对容器内存保留至少 25% 堆外安全余量。".into()
        }
        _ => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn hyp_async_starvation_summary(
    step: &str,
    overtaken_timed_out: u64,
    eligible_timed_out: u64,
    timed_out_overtaken_ratio: Option<f64>,
    ok_overtake_ratio: Option<f64>,
    ok_p10_ms: Option<f64>,
    ok_p90_ms: Option<f64>,
    early_timeout_rate: f64,
    late_timeout_rate: f64,
    lang: Lang,
) -> String {
    let spread_en = match (ok_p10_ms, ok_p90_ms) {
        (Some(p10), Some(p90)) if p10 > 0.0 => {
            format!(
                " (completed tasks P10 {:.1}s vs P90 {:.1}s, {:.1}x spread)",
                p10 / 1000.0,
                p90 / 1000.0,
                p90 / p10
            )
        }
        _ => String::new(),
    };
    let spread_zh = match (ok_p10_ms, ok_p90_ms) {
        (Some(p10), Some(p90)) if p10 > 0.0 => {
            format!(
                "（已完成任务 P10 {:.1}s vs P90 {:.1}s，分化 {:.1}x）",
                p10 / 1000.0,
                p90 / 1000.0,
                p90 / p10
            )
        }
        _ => String::new(),
    };
    if let Some(ratio) =
        timed_out_overtaken_ratio.filter(|_| eligible_timed_out > 0 && overtaken_timed_out > 0)
    {
        match lang {
            Lang::En => format!(
                "Later-submitted tasks on `{step}` repeatedly overtook earlier tasks: {overtaken_timed_out}/{eligible_timed_out} ({:.0}%) timed-out tasks were bypassed by later tasks that completed first (early-half timeout {:.0}% vs late-half {:.0}%){spread_en}. Strongly points to unfair queue scheduling, biased scan ordering, or shard starvation rather than pure throughput saturation.",
                ratio * 100.0,
                early_timeout_rate * 100.0,
                late_timeout_rate * 100.0,
            ),
            Lang::Zh => format!(
                "同一接口 `{step}` 出现显著“后提交反超先提交”现象：{overtaken_timed_out}/{eligible_timed_out}（{:.0}%）个超时任务被更晚提交且顺利完成的任务超车（前半程超时率 {:.0}% vs 后半程 {:.0}%）{spread_zh}。强烈指向后台队列调度不公平、扫描排序偏向或分片饥饿，而非单纯吞吐打满。",
                ratio * 100.0,
                early_timeout_rate * 100.0,
                late_timeout_rate * 100.0,
            ),
        }
    } else {
        let ov_pct = ok_overtake_ratio.unwrap_or(0.0) * 100.0;
        match lang {
            Lang::En => format!(
                "Completed tasks on `{step}` showed severe FIFO order inversion ({ov_pct:.0}% later-submitted pairs finished ahead of earlier ones){spread_en}, indicating unfair queue scheduling, biased claim order, or shard starvation."
            ),
            Lang::Zh => format!(
                "同一接口 `{step}` 的异步完成顺序出现显著逆序超车（{ov_pct:.0}% 后提交任务比先提交任务更早完成）{spread_zh}，指向后台队列调度不公平、拉取排序偏向或热点分片饥饿。"
            ),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn hyp_worker_concurrency_summary(
    rec_per_replica: i64,
    min_rec: i64,
    max_rec: i64,
    rec_total: i64,
    replicas: i64,
    inflight_per_replica: f64,
    q_amp: Option<f64>,
    headroom_summary: &str,
    lang: Lang,
) -> String {
    let amp_txt = q_amp
        .map(|q| format!("{q:.1}x"))
        .unwrap_or_else(|| "—".into());
    match lang {
        Lang::En => {
            let range_part = if min_rec == max_rec {
                format!("total {rec_total} across {replicas} replica(s)")
            } else {
                format!("reference range {min_rec}–{max_rec}, total {rec_total} across {replicas} replica(s)")
            };
            format!(
                "Async tasks queued locally (observed in-flight ~{inflight_per_replica:.1}/replica, completion P95/P50 {amp_txt}) while pod/DB resources still have headroom ({headroom_summary}). Suggest raising your service's async worker/consumer concurrency to ~{rec_per_replica}/replica ({range_part}) and retesting."
            )
        }
        Lang::Zh => {
            let range_part = if min_rec == max_rec {
                format!("{replicas} 副本总并发 {rec_total}")
            } else {
                format!("参考区间 {min_rec}–{max_rec}，{replicas} 副本总并发 {rec_total}")
            };
            format!(
                "异步任务出现本地排队积压（实测在途约 {inflight_per_replica:.1}/副本，完成耗时 P95/P50 放大 {amp_txt}），但容器与数据库连接池仍有余量（{headroom_summary}）。建议将目标服务的异步 Worker / 消费并发度配置调至约 {rec_per_replica}/副本（{range_part}）后同档复测。"
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn retest_worker_concurrency_reason(
    rec_per_replica: i64,
    min_rec: i64,
    max_rec: i64,
    rec_total: i64,
    replicas: i64,
    limiting_resource: &str,
    headroom_summary: &str,
    lang: Lang,
) -> String {
    let lim = worker_limiting_label(limiting_resource, lang);
    match lang {
        Lang::En => {
            let range_part = if min_rec == max_rec {
                format!("total {rec_total} across {replicas} replica(s)")
            } else {
                format!("reference range {min_rec}–{max_rec}; total {rec_total} across {replicas} replica(s)")
            };
            format!(
                "Raise your service's async worker / consumer concurrency parameter to ~{rec_per_replica} per replica ({range_part}) and retest under the same load tier. Current headroom: {headroom_summary}; primary constraint to watch: {lim} (stop increasing if DB pool pending > 0, active > 70%, CPU > 75%, or downstream 429/5xx rises)."
            )
        }
        Lang::Zh => {
            let range_part = if min_rec == max_rec {
                format!("{replicas} 副本合计 {rec_total}")
            } else {
                format!("参考区间 {min_rec}–{max_rec}，{replicas} 副本合计 {rec_total}")
            };
            format!(
                "将目标服务的异步 Worker / 消费并发度配置上调至约 {rec_per_replica}/副本（{range_part}），随后按同档负载复测。当前资源余量：{headroom_summary}；首要关注约束：{lim}（若复测出现 DB 连接池等待 pending > 0、活跃率 > 70%、CPU > 75% 或下游 429/5xx 上升，则停止上调）。"
            )
        }
    }
}

pub fn rpt_l2_worker_meta(status: &str, lang: Lang) -> (&'static str, &'static str, &'static str) {
    match status {
        "underprovisioned" => (
            lang.t("Suggest Raising Concurrency", "建议调高并发度"),
            "warn",
            "suspect",
        ),
        "resource_constrained" => (
            lang.t("Do Not Raise — Resource Bound", "受限于底层资源，暂不调高"),
            "bad",
            "suspect",
        ),
        _ => (lang.t("Healthy", "并发余量正常"), "ok", "cleared"),
    }
}

pub fn rpt_l2_worker_title(lang: Lang) -> &'static str {
    lang.t(
        "Async Worker / Consumer Concurrency Sizing",
        "异步 Worker / 消费并发度评估",
    )
}

#[allow(clippy::too_many_arguments)]
pub fn rpt_l2_worker_detail(
    status: &str,
    inflight_per_replica: f64,
    q_amp: Option<f64>,
    replicas: i64,
    rec_per_replica: Option<i64>,
    min_rec: Option<i64>,
    max_rec: Option<i64>,
    rec_total: Option<i64>,
    limiting_resource: &str,
    headroom_summary: &str,
    lang: Lang,
) -> String {
    let amp_txt = q_amp
        .map(|q| format!("{q:.1}x"))
        .unwrap_or_else(|| "—".into());
    let lim = worker_limiting_label(limiting_resource, lang);
    match (status, lang) {
        ("underprovisioned", Lang::En) => {
            let min_v = min_rec.unwrap_or(1);
            let max_v = max_rec.unwrap_or(1);
            let range_part = if min_v == max_v {
                format!("total {} across {replicas} replica(s)", rec_total.unwrap_or(1))
            } else {
                format!(
                    "range {min_v}–{max_v}, total {} across {replicas} replica(s)",
                    rec_total.unwrap_or(1)
                )
            };
            format!(
                "~{inflight_per_replica:.1} in-flight tasks/replica (E2E P95/P50 {amp_txt} queueing) while resources have headroom ({headroom_summary}). Raise async worker concurrency to ~{}/replica ({range_part}) and retest at the same tier.",
                rec_per_replica.unwrap_or(1),
            )
        }
        ("underprovisioned", Lang::Zh) => {
            let min_v = min_rec.unwrap_or(1);
            let max_v = max_rec.unwrap_or(1);
            let range_part = if min_v == max_v {
                format!("{replicas} 副本总并发 {}", rec_total.unwrap_or(1))
            } else {
                format!(
                    "参考区间 {min_v}–{max_v}，{replicas} 副本总并发 {}",
                    rec_total.unwrap_or(1)
                )
            };
            format!(
                "当前同时在途约 {inflight_per_replica:.1} 个任务/副本，排队使端到端 P95 拉长 {amp_txt}，而机器仍有余量（{headroom_summary}）。建议将异步并发槽位调至约 {}/副本（{range_part}）后同档复测。",
                rec_per_replica.unwrap_or(1),
            )
        }
        ("resource_constrained", Lang::En) => format!(
            "In-flight load reached ~{inflight_per_replica:.1}/replica while {lim} is already near saturation ({headroom_summary}). Hold off on raising worker concurrency until {lim} headroom recovers.",
        ),
        ("resource_constrained", Lang::Zh) => format!(
            "当前在途并发约 {inflight_per_replica:.1}/副本，但 {lim} 已先触及瓶颈（{headroom_summary}）。此刻切勿继续调大 Worker 并发，请先解除 {lim} 瓶颈后再复测。",
        ),
        (_, Lang::En) => format!(
            "Observed in-flight ~{inflight_per_replica:.1}/replica across {replicas} replica(s) (E2E P95/P50 {amp_txt}); no local worker-cap queueing detected ({headroom_summary})."
        ),
        (_, Lang::Zh) => format!(
            "实测在途并发约 {inflight_per_replica:.1}/副本（共 {replicas} 副本，端到端完成 P95/P50 为 {amp_txt}），未观测到明显的本地 Worker 并发上限排队（{headroom_summary}）。"
        ),
    }
}

pub fn diag_md_tuning_heading(lang: Lang) -> &'static str {
    lang.t(
        "## Parameter & Mechanism Tuning Levers",
        "## 机制与参数调优建议",
    )
}

pub fn diag_md_params_heading(lang: Lang) -> &'static str {
    lang.t(
        "## Experiment Parameter Snapshot",
        "## 本次压测关键参数快照",
    )
}

pub fn rpt_tuning_target_val(
    per_r: i64,
    range_txt: &str,
    total: i64,
    reps: i64,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => {
            if range_txt.is_empty() {
                format!("~{per_r}/replica (total {total} across {reps} replica(s))")
            } else {
                format!(
                    "~{per_r}/replica (range {range_txt}; total {total} across {reps} replica(s))"
                )
            }
        }
        Lang::Zh => {
            if range_txt.is_empty() {
                format!("约 {per_r}/副本（{reps} 副本总并发 {total}）")
            } else {
                format!("约 {per_r}/副本（参考区间 {range_txt}，{reps} 副本总并发 {total}）")
            }
        }
    }
}

pub fn diag_warmup_md_line(converged: bool, actual_s: f64, reqs: u64, lang: Lang) -> String {
    match lang {
        Lang::En => {
            if converged {
                format!(
                    "- **Auto-Warmup**: Converged in {actual_s:.1}s ({reqs} warmup requests excluded from steady-state metrics)"
                )
            } else {
                format!(
                    "- **Auto-Warmup**: Reached max warmup cap at {actual_s:.1}s without P95 convergence ({reqs} warmup requests excluded)"
                )
            }
        }
        Lang::Zh => {
            if converged {
                format!(
                    "- **自动稳态预热**：耗时 {actual_s:.1}s 自动收敛（已剔除 {reqs} 次预热请求，不污染稳态延迟统计）"
                )
            } else {
                format!(
                    "- **自动稳态预热**：达到预热上限 {actual_s:.1}s 仍未完全收敛（已剔除 {reqs} 次预热请求，建议关注是否存在过载或抖动）"
                )
            }
        }
    }
}

pub fn diag_cold_start_md_line(open_ms: f64, steady_ms: f64, ratio: f64, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "- **Cold-Start Hint**: Opening P95 ({open_ms:.1}ms) was {ratio:.1}x higher than the steady window ({steady_ms:.1}ms). Enable `--warmup` (or `load.warmup: true`) to exclude cold-start skew."
        ),
        Lang::Zh => format!(
            "- **冷启动提示**：起始窗口 P95（{open_ms:.1}ms）为后续稳态窗口（{steady_ms:.1}ms）的 {ratio:.1} 倍，疑似受冷启动/连接池/JIT 预热影响；建议开启 `--warmup`（或 `load.warmup: true`）以排除预热毛刺。"
        ),
    }
}

pub fn quick_term(key: &str, lang: Lang) -> &'static str {
    match key {
        "title" => lang.t("LoadCompass Quick", "LoadCompass 快速探测"),
        "passed" => lang.t("PASS", "通过"),
        "stopped" => lang.t("STOPPED", "已停测"),
        "failed" => lang.t("FAIL", "失败"),
        "dry_run" => lang.t("DRY-RUN", "演练"),
        "target" => lang.t("Target", "目标"),
        "throughput" => lang.t("Throughput", "吞吐"),
        "result" => lang.t("Result", "结果"),
        "latency" => lang.t("Latency", "延迟"),
        "phases" => lang.t("Phases P95", "阶段 P95"),
        "warmup" => lang.t("Warmup", "预热"),
        "sse" => lang.t("SSE", "SSE 流"),
        "ws" => lang.t("WebSocket", "WebSocket"),
        "errors" => lang.t("Errors", "错误"),
        "artifacts" => lang.t("Artifacts", "产物目录"),
        "stop_reason" => lang.t("Stop Guard", "停测原因"),
        _ => "",
    }
}

pub fn quick_term_throughput(
    reqs: u64,
    dur_s: f64,
    rps: f64,
    peak_vus: Option<u64>,
    lang: Lang,
) -> String {
    match (lang, peak_vus) {
        (Lang::En, Some(v)) => {
            format!("{reqs} reqs in {dur_s:.1}s ({rps:.1} req/s · peak {v} VUs)")
        }
        (Lang::En, None) => format!("{reqs} reqs in {dur_s:.1}s ({rps:.1} req/s)"),
        (Lang::Zh, Some(v)) => {
            format!("{reqs} 次请求 · 耗时 {dur_s:.1}s · {rps:.1} req/s · 并发峰值 {v}")
        }
        (Lang::Zh, None) => format!("{reqs} 次请求 · 耗时 {dur_s:.1}s · {rps:.1} req/s"),
    }
}

pub fn quick_term_result(
    ok_pct: f64,
    biz_ok: u64,
    reqs: u64,
    err_pct: f64,
    failed: u64,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => {
            format!("Biz OK {ok_pct:.1}% ({biz_ok}/{reqs}) · HTTP Error {err_pct:.2}% ({failed})")
        }
        Lang::Zh => {
            format!("业务通过 {ok_pct:.1}% ({biz_ok}/{reqs}) · HTTP 失败 {err_pct:.2}% ({failed})")
        }
    }
}

pub fn quick_term_latency(p50: f64, p95: f64, p99: f64, max: f64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("P50 {p50:.1}ms · P95 {p95:.1}ms · P99 {p99:.1}ms · Max {max:.1}ms"),
        Lang::Zh => format!("P50 {p50:.1}ms · P95 {p95:.1}ms · P99 {p99:.1}ms · 最大 {max:.1}ms"),
    }
}

pub fn quick_term_phases(conn: f64, tls: f64, wait: f64, recv: f64, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "connect {conn:.1}ms · tls {tls:.1}ms · wait(TTFB) {wait:.1}ms · recv {recv:.1}ms"
        ),
        Lang::Zh => {
            format!("建连 {conn:.1}ms · TLS {tls:.1}ms · 等待(TTFB) {wait:.1}ms · 接收 {recv:.1}ms")
        }
    }
}

pub fn quick_term_warmup(converged: bool, actual_s: f64, reqs: u64, lang: Lang) -> String {
    match (lang, converged) {
        (Lang::En, true) => format!("converged in {actual_s:.1}s ({reqs} warmup reqs excluded)"),
        (Lang::En, false) => format!("cap reached at {actual_s:.1}s ({reqs} warmup reqs excluded)"),
        (Lang::Zh, true) => format!("{actual_s:.1}s 自动收敛（已剔除 {reqs} 次预热请求）"),
        (Lang::Zh, false) => format!("达上限 {actual_s:.1}s 切入采样（已剔除 {reqs} 次预热请求）"),
    }
}

pub fn quick_term_sse(events: u64, avg: f64, ttft50: f64, ttft95: f64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{events} events ({avg:.1}/stream) · TTFT P50 {ttft50:.1}ms · P95 {ttft95:.1}ms"),
        Lang::Zh => format!("共 {events} 条事件（均 {avg:.1}/流）· 首事件 TTFT P50 {ttft50:.1}ms · P95 {ttft95:.1}ms"),
    }
}

pub fn quick_term_ws(recv: u64, comp_pct: f64, rtt50: f64, rtt95: f64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{recv} replies ({comp_pct:.1}% completed) · RTT P50 {rtt50:.1}ms · P95 {rtt95:.1}ms"),
        Lang::Zh => format!("收到 {recv} 条回复（完成率 {comp_pct:.1}%）· 往返 RTT P50 {rtt50:.1}ms · P95 {rtt95:.1}ms"),
    }
}

pub fn rpt_bystep_sub(sel_note: &str, count: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{sel_note} · {count} endpoints"),
        Lang::Zh => format!("{sel_note} · 共 {count} 个接口"),
    }
}

pub fn rpt_hero_bound(
    rps: &str,
    ok_rps: &str,
    biz_pct: &str,
    p95: &str,
    lang: Lang,
) -> (String, String, String) {
    match lang {
        Lang::En => (
            format!("Verified Capacity Lower Bound: {rps} req/s"),
            format!("At steady {rps} req/s, business success is {biz_pct}, P95 latency is {p95} ms, and all 6 layers remain healthy."),
            format!("Measured steady {rps} req/s (business OK {ok_rps} req/s)."),
        ),
        Lang::Zh => (
            format!("已确立稳定容量下界：{rps} req/s"),
            format!("在稳态 {rps} req/s 下，业务成功率 {biz_pct}，P95 延迟 {p95} ms，六层观测均未见饱和。"),
            format!("稳态实测 {rps} req/s（业务成功 {ok_rps} req/s）。"),
        ),
    }
}

pub fn rpt_hero_bn_hdr(conf: &str, name: &str, lang: Lang) -> (String, String) {
    match lang {
        Lang::En => (
            format!("Primary Bottleneck · {conf}"),
            format!("Bottleneck Focus: {name}"),
        ),
        Lang::Zh => (
            format!("核心瓶颈定位 · {conf}"),
            format!("瓶颈聚焦：{name}"),
        ),
    }
}

pub fn rpt_hero_hold_p95(
    p95: &str,
    steady_rps: &str,
    limit: &str,
    biz_pct: &str,
    http_fail: i64,
    lang: Lang,
) -> (String, String) {
    match lang {
        Lang::En => (
            format!("Breached · P95 Latency {p95} ms"),
            format!("Exceeded {limit} ms cap at {steady_rps} req/s (biz success {biz_pct}, HTTP failed {http_fail})."),
        ),
        Lang::Zh => (
            format!("未达标 · P95 延迟 {p95} ms"),
            format!("实测 {steady_rps} req/s 下已超出 {limit} ms 上限（业务成功 {biz_pct}，HTTP 失败 {http_fail} 次）。"),
        ),
    }
}

pub fn rpt_hero_hold_breach(
    steady_rps: &str,
    p95: &str,
    biz_pct: &str,
    http_fail: i64,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => format!("At {steady_rps} req/s, P95 latency is {p95} ms, biz success {biz_pct}, HTTP failed {http_fail}."),
        Lang::Zh => format!("实测 {steady_rps} req/s 下 P95 延迟 {p95} ms，业务成功 {biz_pct}，HTTP 失败 {http_fail} 次。"),
    }
}

pub fn rpt_hero_hold_inv(
    planned_rps: &str,
    steady_rps: &str,
    peak_vus: &str,
    max_conc: i64,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => format!("Planned {planned_rps} req/s vs. actual steady {steady_rps} req/s (VU {peak_vus}/{max_conc})."),
        Lang::Zh => format!("计划 {planned_rps} req/s，稳态实际到达 {steady_rps} req/s（VU {peak_vus}/{max_conc}）。"),
    }
}

pub fn rpt_hero_hold_inc(steady_rps: &str, p95: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Measured steady {steady_rps} req/s, P95 {p95} ms, but observability coverage did not meet lower-bound requirements."),
        Lang::Zh => format!("实测稳态 {steady_rps} req/s，P95 {p95} ms，但观测覆盖未满足下界条件。"),
    }
}

pub fn rpt_hero_inv_explainer_parts(
    p95: &str,
    max_conc: i64,
    dropped: i64,
    lang: Lang,
) -> (&'static str, String) {
    match lang {
        Lang::En => (
            "Why is the verdict marked \"Invalid Measurement\"?",
            format!(
                "Latency surged to {p95} ms and saturated all {max_conc} generator concurrency slots, causing {dropped} dropped iterations. While the bottleneck above is exposed, strict accounting refuses to claim this throughput as a valid lower bound; address the bottleneck first and retest with a higher concurrency cap."
            ),
        ),
        Lang::Zh => (
            "为什么顶部标注「测量失真」？",
            format!(
                "本次接口延迟已飙升至 {p95} ms，同时把压测机 {max_conc} 个并发槽位全部占满导致掉迭代（{dropped} 次）。因此虽然已暴露上述核心瓶颈，但严格口径下不能将本次流量作为有效容量下界；建议先排查上述瓶颈，再以更高并发上限复测。"
            ),
        ),
    }
}

pub fn rpt_layers_heading_parts(
    cleared: usize,
    suspect: usize,
    lang: Lang,
) -> (&'static str, String) {
    match lang {
        Lang::En => (
            "6-Layer Elimination & Bottleneck Isolation",
            format!("{cleared} cleared · {suspect} suspect"),
        ),
        Lang::Zh => (
            "分层排障与瓶颈定位",
            format!("已排除 {cleared} 层 · 高危聚焦 {suspect} 层"),
        ),
    }
}

pub fn rpt_followup_actions_summary(n: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "{n} additional retest / observability suggestion(s) (non-blocking for current bottleneck)"
        ),
        Lang::Zh => format!("还有 {n} 项复测完善与观测补齐建议（不影响当前瓶颈定位）"),
    }
}

pub fn rpt_l2_iso_details_summary(n: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!("View {n}-domain isolation contract details"),
        Lang::Zh => format!("查看 {n} 域隔离契约明细"),
    }
}

pub fn rpt_layers_cleared_prefix(cleared: usize, total: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!("✓ Cleared {cleared}/{total} layers:"),
        Lang::Zh => format!("✓ 已排除 {cleared}/{total} 层："),
    }
}

pub fn rpt_layer_tag(num: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Layer {num}"),
        Lang::Zh => format!("第 {num} 层"),
    }
}

pub fn rpt_trace_uncollected_summary(count: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Slow Request Trace Samples ({count} W3C trace_id captured · tracing backend not attached)"
        ),
        Lang::Zh => format!("慢请求链路样本（已记录 {count} 条 W3C trace_id · 未接入链路追踪）"),
    }
}

pub fn rpt_planned_load_summary(
    rps: &str,
    max_conc: i64,
    dur_s: Option<i64>,
    drain_s: Option<i64>,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => {
            let mut s = format!("{rps} req/s · max concurrency {max_conc}");
            if let Some(d) = dur_s {
                s.push_str(&format!(" · duration {d}s"));
            }
            if let Some(dr) = drain_s {
                s.push_str(&format!(" · drain {dr}s"));
            }
            s
        }
        Lang::Zh => {
            let mut s = format!("{rps} req/s · 并发上限 {max_conc}");
            if let Some(d) = dur_s {
                s.push_str(&format!(" · 持续 {d}s"));
            }
            if let Some(dr) = drain_s {
                s.push_str(&format!(" · 排空窗 {dr}s"));
            }
            s
        }
    }
}

pub fn rpt_p95_cap(lim: Option<&str>, lang: Lang) -> String {
    match (lim, lang) {
        (Some(l), Lang::En) => format!(" / cap {l} ms"),
        (Some(l), Lang::Zh) => format!(" / 上限 {l} ms"),
        (None, _) => " / ms".into(),
    }
}

pub fn rpt_cpu_cap_txt(pct_str: Option<&str>, lang: Lang) -> String {
    match (pct_str, lang) {
        (Some(p), Lang::En) => format!("{p} of limit"),
        (Some(p), Lang::Zh) => format!("占限额 {p}"),
        (None, Lang::En) => "limit unknown".into(),
        (None, Lang::Zh) => "未提供限额".into(),
    }
}

pub fn rpt_mem_txt(peak: &str, pct_str: Option<&str>, lang: Lang) -> String {
    match (pct_str, lang) {
        (Some(p), Lang::En) => format!("Memory {peak} MiB ({p})"),
        (Some(p), Lang::Zh) => format!("内存 {peak} MiB ({p})"),
        (None, Lang::En) => format!("Memory {peak} MiB"),
        (None, Lang::Zh) => format!("内存 {peak} MiB"),
    }
}

pub fn rpt_kpi_plan(planned: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("/ plan {planned}"),
        Lang::Zh => format!("/ 计划 {planned}"),
    }
}

pub fn rpt_kpi_ratio(ratio: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Ratio {ratio}"),
        Lang::Zh => format!("达标 {ratio}"),
    }
}

pub fn rpt_kpi_drop_vu(dropped: i64, peak_vus: &str, max_conc: i64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Drop {dropped} · VU {peak_vus}/{max_conc}"),
        Lang::Zh => format!("掉迭代 {dropped} · VU {peak_vus}/{max_conc}"),
    }
}

pub fn rpt_kpi_iter(iter_pct: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Iter {iter_pct}"),
        Lang::Zh => format!("终态/迭代 {iter_pct}"),
    }
}

pub fn rpt_kpi_http_fail(http_ok: &str, fail: i64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("HTTP {http_ok} · Fail {fail}"),
        Lang::Zh => format!("HTTP {http_ok} · 失败 {fail}"),
    }
}

pub fn rpt_kpi_max_samples(max_lat: &str, obs: i64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Max {max_lat} · n={obs}"),
        Lang::Zh => format!("Max {max_lat} · 样本 {obs}"),
    }
}

pub fn rpt_kpi_deps_rec(deps: &str, rec: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Deps {deps} · Rec {rec}"),
        Lang::Zh => format!("依赖 {deps} · 恢复 {rec}"),
    }
}

pub fn rpt_buckets_note(n: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{n} one-second buckets"),
        Lang::Zh => format!("共 {n} 个 1 秒桶"),
    }
}

pub fn rpt_appendix_summary(ces: usize, gaps: usize, hyps: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Audit Details ({ces} counterexamples/caveats · {gaps} gaps · {hyps} hypotheses)"
        ),
        Lang::Zh => {
            format!("核验明细与原始审计项（{ces} 项反例/提示 · {gaps} 项缺口 · {hyps} 条归因假设）")
        }
    }
}

pub fn exec_status_label(status: &str, lang: Lang) -> &str {
    match status {
        "passed" => lang.t("Run completed", "发压完整结束"),
        "stopped" => lang.t("Stopped by guard", "守卫主动停测"),
        "failed" => lang.t("Run failed", "发压异常失败"),
        "timeout" => lang.t("Run timed out", "发压超时中止"),
        "dry-run" => lang.t("Dry-run (no traffic)", "演练校验（未发压）"),
        other => other,
    }
}

pub fn rpt_diag_footer_meta(rev_esc: &str, run_esc: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Rev {rev_esc} · Run ID {run_esc}"),
        Lang::Zh => format!("版本 {rev_esc} · 运行编号 {run_esc}"),
    }
}

pub fn rpt_trace_more_spans_summary(extra_count: usize, max_ms: &str, lang: Lang) -> String {
    match lang {
        Lang::En => {
            format!("Show {extra_count} remaining low-latency span(s) (each <= {max_ms} ms)")
        }
        Lang::Zh => format!("展开其余 {extra_count} 个低耗时 Span（单请求累计均 <= {max_ms} ms）"),
    }
}

pub fn rpt_trace_step_parts(
    trace_count: usize,
    top_ms: &str,
    top_share: &str,
    lang: Lang,
) -> (&'static str, String, String) {
    match lang {
        Lang::En => (
            "Endpoint ",
            format!("{trace_count} slow trace(s)"),
            format!("Top span {top_ms} ms ({top_share})"),
        ),
        Lang::Zh => (
            "接口 ",
            format!("命中 {trace_count} 条慢链路"),
            format!("最慢 Span 占单请求 {top_ms} ms（{top_share}）"),
        ),
    }
}

pub fn rpt_trace_step_more_summary(
    step: &str,
    extra_count: usize,
    max_ms: &str,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => format!(
            "Show {extra_count} remaining low-latency span(s) for {step} (each <= {max_ms} ms)"
        ),
        Lang::Zh => {
            format!("展开 {step} 其余 {extra_count} 个低耗时 Span（单请求累计均 <= {max_ms} ms）")
        }
    }
}

pub fn rpt_trace_samples_summary(count: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Inspect {count} slow request W3C trace_id sample(s) (copy to Tempo / Jaeger / Zipkin)"
        ),
        Lang::Zh => {
            format!("查看慢请求 W3C trace_id 样本（共 {count} 条 · 可复制到追踪系统查瀑布图）")
        }
    }
}

pub fn rpt_trace_async_completion(comp_ms: f64, timed_out: bool, lang: Lang) -> String {
    match (lang, timed_out) {
        (Lang::Zh, true) => format!("终态超时 {comp_ms:.1}"),
        (Lang::Zh, false) => format!("终态 {comp_ms:.1}"),
        (Lang::En, true) => format!("timeout {comp_ms:.1}"),
        (Lang::En, false) => format!("async {comp_ms:.1}"),
    }
}

pub fn ce_trace_backend_unavailable(backend: &str, err: Option<&str>, lang: Lang) -> String {
    let reason = err.unwrap_or("unreachable");
    match lang {
        Lang::En => format!(
            "Tracing backend `{backend}` was unreachable ({reason}); internal SQL/RPC span attribution is missing. Check Tempo/Jaeger/Zipkin Pod health (OOM/CrashLoopBackOff/network) and re-run `lc traces`."
        ),
        Lang::Zh => format!(
            "追踪后端 `{backend}` 不可达或疑似宕机（{reason}），本次缺失内部 SQL/RPC 链路拆解；请先排查 Tempo/Jaeger/Zipkin Pod 健康状态（如 OOM / CrashLoopBackOff）后重跑 `lc traces`。"
        ),
    }
}

pub fn ce_traces_not_found(backend: &str, queried: u64, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Tracing backend `{backend}` responded but returned 0/{queried} slow traces; check OTLP export, W3C traceparent propagation, sampling rate, or retention window."
        ),
        Lang::Zh => format!(
            "已查询追踪后端 `{backend}` 但命中 0/{queried} 条慢链路；请检查应用 OTLP 上报、W3C traceparent 透传、采样率或数据保留时长。"
        ),
    }
}

pub fn rpt_trace_backend_unavailable(
    backend: &str,
    queried: u64,
    err: Option<&str>,
    lang: Lang,
) -> String {
    let b = if backend.is_empty() { "trace" } else { backend };
    let reason = err.unwrap_or("unreachable");
    match lang {
        Lang::En => format!(
            "Tracing backend unavailable: `{b}` returned 0/{queried} traces ({reason}). Internal SQL/RPC spans could not be collected — verify Tempo/Jaeger/Zipkin Pod health (OOMKilled / CrashLoopBackOff) before re-running `lc traces`."
        ),
        Lang::Zh => format!(
            "追踪后端不可达 / 疑似宕机：`{b}` 命中 0/{queried} 条链路（原因：{reason}），未能拉取内部 SQL / RPC Span 拆解。请先检查 Tempo / Jaeger / Zipkin Pod 状态（如 OOMKilled / CrashLoopBackOff）恢复后再复查。"
        ),
    }
}

pub fn rpt_traces_not_found(backend: &str, queried: u64, lang: Lang) -> String {
    let b = if backend.is_empty() { "trace" } else { backend };
    match lang {
        Lang::En => format!(
            "Tracing backend `{b}` responded cleanly but returned 0/{queried} traces. Check application OTLP exporter health, W3C traceparent propagation, sampling probability, or retention."
        ),
        Lang::Zh => format!(
            "已查询追踪后端 `{b}` 但 0/{queried} 条慢链路未命中。请排查应用 OTLP 上报是否正常、W3C traceparent 透传、采样率或追踪保留时长。"
        ),
    }
}

pub fn retest_trace_span_reason(
    op: &str,
    kind: &str,
    avg_calls: f64,
    tot_ms: f64,
    share: f64,
    n_plus_one: bool,
    lang: Lang,
) -> String {
    let k_lbl = trace_kind_label(kind, lang);
    let share_pct = format!("{:.1}%", share * 100.0);
    match lang {
        Lang::En => {
            if n_plus_one {
                format!(
                    "Eliminate the N+1 loop on `{op}` ({k_lbl}, avg {avg_calls:.1} calls/trace, {tot_ms:.1} ms / {share_pct}) via batching or caching, then retest under identical conditions."
                )
            } else if avg_calls >= 1.5 {
                format!(
                    "Eliminate duplicate calls or parallelize `{op}` ({k_lbl}, avg {avg_calls:.1} calls/trace, {tot_ms:.1} ms / {share_pct}), then retest under identical conditions."
                )
            } else {
                format!(
                    "Optimize `{op}` ({k_lbl}, {tot_ms:.1} ms / {share_pct} per slow trace), then retest under identical conditions and verify via `lc compare`."
                )
            }
        }
        Lang::Zh => {
            if n_plus_one {
                format!(
                    "优先消除 `{op}`（{k_lbl}，单请求均调用 {avg_calls:.1} 次，累计 {tot_ms:.1} ms / 占 {share_pct}）的 N+1 循环调用（批量查询或缓存），随后同条件复测对比。"
                )
            } else if avg_calls >= 1.5 {
                format!(
                    "优先消除 `{op}`（{k_lbl}，单请求重复调用 {avg_calls:.1} 次，累计 {tot_ms:.1} ms / 占 {share_pct}）的重复调用或改为并行/缓存，随后同条件复测并用 `lc compare` 核验收益。"
                )
            } else {
                format!(
                    "优先优化 `{op}`（{k_lbl}，单请求耗时 {tot_ms:.1} ms / 占 {share_pct}），随后同条件复测并用 `lc compare` 核验收益。"
                )
            }
        }
    }
}

pub fn rpt_cmp_subline_parts(
    env: &str,
    sc: &str,
    b_run: &str,
    b_v: &str,
    c_run: &str,
    c_v: &str,
    lang: Lang,
) -> (String, String) {
    match lang {
        Lang::En => (
            format!("{env} / scenario {sc}"),
            format!("Baseline {b_run} ({b_v}) vs. Candidate {c_run} ({c_v})"),
        ),
        Lang::Zh => (
            format!("{env}　/　场景 {sc}"),
            format!("基线 {b_run} ({b_v})　vs　候选 {c_run} ({c_v})"),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn diag_md_lines(
    kind: &str,
    a: &str,
    b: &str,
    c: &str,
    d: &str,
    e: &str,
    f: &str,
    lang: Lang,
) -> String {
    match (kind, lang) {
        ("planned", Lang::En) => format!("- Planned load: {a} req/s ({b} iter/s x {c}s, max_concurrency {d})"),
        ("planned", Lang::Zh) => format!("- 计划负载: {a} req/s ({b} iter/s × {c}s, 上限并发 {d})"),
        ("arrival", Lang::En) => format!("- Actual arrival: steady {a} req/s (ratio {b}), total requests {c}, dropped {d}, peak VU {e}"),
        ("arrival", Lang::Zh) => format!("- 实际到达: 稳态 {a} req/s (达标比 {b}), 总请求 {c}, 掉迭代 {d}, VU 峰值 {e}"),
        ("http", Lang::En) => format!("- HTTP transport: success_rate {a}, failed_requests {b}"),
        ("http", Lang::Zh) => format!("- 协议成功 (HTTP): 成功率 {a}, 失败请求 {b}"),
        ("biz", Lang::En) => format!("- Business success: request-level {a} ({b}/{c}), iteration-level {d}"),
        ("biz", Lang::Zh) => format!("- 业务成功: 请求级 {a} ({b}/{c}), 迭代级 {d}"),
        ("lat", Lang::En) => format!("- Latency (ms): P50={a}, P95={b}, P99={c}, Max={d} (n={e})"),
        ("lat", Lang::Zh) => format!("- 延迟 (ms): P50={a}, P95={b}, P99={c}, Max={d} (样本 {e})"),
        ("bound", Lang::En) => format!("- Verified steady lower bound: **{a} req/s** (business OK {b} req/s, P95={c} ms)"),
        ("bound", Lang::Zh) => format!("- 稳态实测下界: **{a} req/s** (业务成功 {b} req/s, P95={c} ms)"),
        ("boundary", Lang::En) => format!("- Boundary: {a}"),
        ("boundary", Lang::Zh) => format!("- 边界: {a}"),
        ("l2_sub", Lang::En) => format!("- Submit success: {a} ({b}/{c}), submit P95={d}ms"),
        ("l2_sub", Lang::Zh) => format!("- 受理成功率: {a} ({b}/{c}), 提交 P95={d}ms"),
        ("l2_term", Lang::En) => format!("- Terminal success: {a} ({b}/{c}), E2E completion P95={d}ms"),
        ("l2_term", Lang::Zh) => format!("- 终态完成率: {a} ({b}/{c}), 端到端完成 P95={d}ms"),
        ("l2_gates", Lang::En) => format!("- Misrouting probe: passed={a} (status={b}); Drain: drained={c}; Cleanup: passed={d} (status={e}); Residue: {f}"),
        ("l2_gates", Lang::Zh) => format!("- 防误路由探针: passed={a} (status={b}); 停压排空: drained={c}; 自动清理: passed={d} (status={e}); 残留核验: {f}"),
        ("l2_worker", Lang::En) => format!("- Async worker concurrency sizing ({a}): {b}"),
        ("l2_worker", Lang::Zh) => format!("- 异步 Worker 并发度评估 ({a}): {b}"),
        ("l2_fairness", Lang::En) => format!("- Async queue fairness alert ({a}): {b}"),
        ("l2_fairness", Lang::Zh) => format!("- 异步队列公平性告警 ({a}): {b}"),
        ("l2_iso", Lang::En) => format!("- Isolation dependencies: {a}"),
        ("l2_iso", Lang::Zh) => format!("- 隔离依赖边界: {a}"),
        ("l3_tr", Lang::En) => format!("- Correlated traces: {a} (completed {b}, failed {c}), E2E P95={d}ms"),
        ("l3_tr", Lang::Zh) => format!("- 关联链路数: {a} (完成 {b}, 失败 {c}), 端到端 P95={d}ms"),
        ("l3_resil", Lang::En) => format!("- Resilience: retries {a}, duplicates {b}, consumer_restarts {c}, late_cb_rejected {d}, unmarked_rejected {e}"),
        ("l3_resil", Lang::Zh) => format!("- 韧性统计: 重试 {a}, 重复投递 {b}, 消费者重启 {c}, 晚到回调拒绝 {d}, 无标记拒绝 {e}"),
        ("l3_hop", Lang::En) => format!("- `{a}` ({b}, {c}): hops {d}, P50={e}ms, P95={f}"),
        ("l3_hop", Lang::Zh) => format!("- `{a}` ({b}, {c}): 跳数 {d}, P50={e}ms, P95={f}"),
        ("l3_diffs", Lang::En) => format!("- Environment diffs: {a}"),
        ("l3_diffs", Lang::Zh) => format!("- 环境差异披露: {a}"),
        ("step", Lang::En) => format!("- `{a}`: reqs {b} ({c}), biz_ok {d}, http_failed {e}, {f}"),
        ("step", Lang::Zh) => format!("- `{a}`: 请求 {b} ({c}), 业务成功 {d}, HTTP 失败 {e}, {f}"),
        ("hyp", Lang::En) => format!("- `{a}` (confidence {b}): {c}"),
        ("hyp", Lang::Zh) => format!("- `{a}` (置信度 {b}): {c}"),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------------
// Distributed Trace (Tempo / Jaeger / Zipkin) Localization
// ---------------------------------------------------------------------------

pub fn trace_kind_label(kind: &str, lang: Lang) -> &'static str {
    match kind {
        "db" => lang.t("DB / SQL", "数据库 SQL"),
        "http_client" => lang.t("Downstream RPC", "下游 HTTP/RPC"),
        "messaging" => lang.t("Messaging", "消息队列"),
        "http_server" => lang.t("HTTP Server", "服务端入口"),
        _ => lang.t("Internal", "应用内部"),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn hyp_trace_span_summary(
    op: &str,
    kind: &str,
    avg_calls: f64,
    p95_ms: f64,
    total_ms: f64,
    share_pct: &str,
    n_plus_one: bool,
    found_traces: u64,
    lang: Lang,
) -> String {
    let k_lbl = trace_kind_label(kind, lang);
    let n1_note = if n_plus_one {
        lang.t(
            " (N+1 loop suspected: multiple calls per request)",
            "（疑似 N+1 循环调用：单请求内重复触发多次）",
        )
    } else {
        ""
    };
    match lang {
        Lang::En => format!(
            "Distributed traces ({found_traces} slow traces) pinpoint `{op}` ({k_lbl}) as the dominant bottleneck: avg {avg_calls:.1} calls/trace, single P95 {p95_ms:.1} ms, cumulative {total_ms:.1} ms/trace ({share_pct} of trace){n1_note}."
        ),
        Lang::Zh => format!(
            "分布式链路追踪（已聚合 {found_traces} 条慢请求链路）定位到核心热点 `{op}`（{k_lbl}）：平均单请求调用 {avg_calls:.1} 次，单次 P95 {p95_ms:.1} ms，单请求累计耗时 {total_ms:.1} ms（占链路总耗时 {share_pct}）{n1_note}。"
        ),
    }
}

pub fn rpt_trace_bar_parts(
    backend: &str,
    found: u64,
    queried: u64,
    total_spans: u64,
    lang: Lang,
) -> (&'static str, String) {
    let b = if backend.is_empty() { "otlp" } else { backend };
    match lang {
        Lang::En => (
            "Top Internal Spans Share per Slow Trace",
            format!(
                "Backend: {b} · {found}/{queried} traces found · {total_spans} spans aggregated"
            ),
        ),
        Lang::Zh => (
            "慢请求链路内部热点 Span 耗时占比",
            format!("追踪后端：{b} · 命中 {found}/{queried} 条链路 · 聚合 {total_spans} 个 Span"),
        ),
    }
}

pub fn rpt_trace_sub(backend: &str, found: u64, queried: u64, lang: Lang) -> String {
    let b = if backend.is_empty() { "otlp" } else { backend };
    match lang {
        Lang::En => format!("{b} · {found}/{queried} slow traces"),
        Lang::Zh => format!("{b} · 命中 {found}/{queried} 条慢请求链路"),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn diag_md_trace_span_line(
    op: &str,
    kind_lbl: &str,
    avg_calls: &str,
    p95_ms: &str,
    total_ms: &str,
    share: &str,
    n_plus_one: bool,
    lang: Lang,
) -> String {
    let n1 = if n_plus_one {
        lang.t(" [N+1 suspect]", " [疑似 N+1]")
    } else {
        ""
    };
    match lang {
        Lang::En => format!(
            "- `{op}` ({kind_lbl}): avg {avg_calls} calls/trace, single P95={p95_ms}ms, cumulative={total_ms}ms/trace ({share}){n1}"
        ),
        Lang::Zh => format!(
            "- `{op}`（{kind_lbl}）：单请求均值 {avg_calls} 次，单次 P95={p95_ms}ms，单请求累计={total_ms}ms（占比 {share}）{n1}"
        ),
    }
}

pub fn diag_md_slow_trace_line(
    trace_id: &str,
    step: &str,
    dur_ms: &str,
    ttfb_ms: &str,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => {
            format!("- `trace_id={trace_id}` (step `{step}`): total={dur_ms}ms, TTFB={ttfb_ms}ms")
        }
        Lang::Zh => {
            format!("- `trace_id={trace_id}`（步骤 `{step}`）：总耗时={dur_ms}ms，TTFB={ttfb_ms}ms")
        }
    }
}

pub fn traces_markdown(doc: &Value, lang: Lang) -> String {
    let target = &doc["target"];
    let backend = doc["backend"].as_str().unwrap_or("auto");
    let found = doc["found_traces"].as_u64().unwrap_or(0);
    let queried = doc["queried_traces"].as_u64().unwrap_or(0);
    let total_spans = doc["total_spans"].as_u64().unwrap_or(0);

    let mut lines = vec![
        lang.t(
            "# LoadCompass Distributed Trace Span Summary",
            "# LoadCompass 分布式链路 Span 聚合分析",
        )
        .to_string(),
        String::new(),
        format!("- run: `{}`", doc["run"].as_str().unwrap_or("unknown")),
        format!(
            "- target: `{} / {} / {}`",
            target["service"].as_str().unwrap_or(""),
            target["environment"].as_str().unwrap_or(""),
            target["revision"].as_str().unwrap_or(""),
        ),
        format!("- scenario: `{}`", doc["scenario"].as_str().unwrap_or("")),
        match lang {
            Lang::En => format!(
                "- backend: `{backend}` · found **{found}/{queried}** slow traces ({total_spans} spans)"
            ),
            Lang::Zh => format!(
                "- 追踪后端: `{backend}` · 命中 **{found}/{queried}** 条慢请求链路（共 {total_spans} 个 Span）"
            ),
        },
        String::new(),
        lang.t("## Top Slow Internal Spans", "## 热点内部 Span 排行")
            .to_string(),
        String::new(),
    ];

    if let Some(spans) = doc["top_spans"].as_array() {
        if spans.is_empty() {
            let status = doc["backend_status"].as_str().unwrap_or("");
            if status == "unreachable" {
                let err = doc["backend_error"].as_str();
                lines.push(format!(
                    "- **{}**",
                    rpt_trace_backend_unavailable(backend, queried, err, lang)
                ));
            } else if status == "empty" && queried > 0 {
                lines.push(format!(
                    "- {}",
                    rpt_traces_not_found(backend, queried, lang)
                ));
            } else {
                lines.push(
                    lang.t(
                        "- No spans returned from tracing backend.",
                        "- 追踪后端未返回任何 Span（请确认目标服务已上报 OTLP/Jaeger/Zipkin 链路）。",
                    )
                    .to_string(),
                );
            }
        } else {
            lines.push(
                lang.t(
                    "| Operation | Kind | Calls/Trace | Single P50 (ms) | Single P95 (ms) | Avg Total/Trace (ms) | Share |",
                    "| 操作 / Span | 类型 | 单请求调用次数 | 单次 P50 (ms) | 单次 P95 (ms) | 单请求累计耗时 (ms) | 占比 |",
                )
                .to_string(),
            );
            lines.push("| --- | --- | ---: | ---: | ---: | ---: | ---: |".into());
            for sp in spans {
                let op = sp["operation"].as_str().unwrap_or("");
                let kind = trace_kind_label(sp["kind"].as_str().unwrap_or("internal"), lang);
                let calls = sp["avg_calls_per_trace"]
                    .as_f64()
                    .map(|v| format!("{v:.2}"))
                    .unwrap_or_else(|| "—".into());
                let p50 = sp["p50_ms"]
                    .as_f64()
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "—".into());
                let p95 = sp["p95_ms"]
                    .as_f64()
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "—".into());
                let tot = sp["total_ms_per_trace_avg"]
                    .as_f64()
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "—".into());
                let sh = sp["share_of_trace_avg"]
                    .as_f64()
                    .map(|v| format!("{:.1}%", v * 100.0))
                    .unwrap_or_else(|| "—".into());
                let flag = if sp["n_plus_one_suspect"].as_bool() == Some(true) {
                    lang.t(" **(N+1)**", " **(疑似 N+1)**")
                } else {
                    ""
                };
                lines.push(format!(
                    "| `{op}`{flag} | {kind} | {calls} | {p50} | {p95} | {tot} | {sh} |"
                ));
            }
        }
    }

    if let Some(traces) = doc["traces"].as_array() {
        if !traces.is_empty() {
            lines.push(String::new());
            lines.push(
                lang.t("## Queried Slow Traces", "## 慢请求链路明细")
                    .to_string(),
            );
            lines.push(String::new());
            for tr in traces {
                let tid = tr["trace_id"].as_str().unwrap_or("");
                let step = tr["step"].as_str().unwrap_or("");
                let dur = tr["duration_ms"].as_f64().unwrap_or(0.0);
                let cnt = tr["span_count"].as_u64().unwrap_or(0);
                let top = tr["top_span"].as_str().unwrap_or("—");
                lines.push(match lang {
                    Lang::En => format!(
                        "- `{tid}` (step `{step}`, {dur:.1} ms, {cnt} spans) → top span: {top}"
                    ),
                    Lang::Zh => format!(
                        "- `{tid}`（步骤 `{step}`，{dur:.1} ms，{cnt} 个 Span）→ 最慢 Span：{top}"
                    ),
                });
            }
        }
    }

    lines.join("\n")
}

pub fn suite_rpt(key: &str, lang: Lang) -> &'static str {
    match key {
        "header_tag" => lang.t("Executive Summary", "性能压测综合汇报"),
        "multi_service_title" => lang.t(
            "Multi-Service Performance Executive Summary",
            "多服务性能压测综合汇报",
        ),
        "multi_env" => lang.t("multiple environments", "多环境"),
        "part1_title" => lang.t("Executive Conclusion & Capacity", "核心结论与业务承载"),
        "part2_title" => lang.t("Scenario Results Overview", "典型场景实测明细"),
        "part3_title" => lang.t("Scope & Boundary Disclosures", "测试范围与口径说明"),
        "hero_kicker" => lang.t("OVERALL ASSESSMENT", "综合压测评估"),
        "status_all_ok" => lang.t("All Scenarios Verified", "全部场景达标"),
        "status_core_ok" => lang.t("Core Scenarios Verified", "核心场景达标"),
        "status_review" => lang.t("Needs Review", "需复核"),
        "status_bad" => lang.t("Bottlenecks Found", "存在性能瓶颈"),
        "card1_label" => lang.t("Verified Capacity", "已验证业务承载"),
        "card2_label" => lang.t("Resource Headroom", "资源水位（CPU / 内存）"),
        "card3_label" => lang.t("Stability & Scaling", "稳定性与扩容建议"),
        "col_scenario" => lang.t("Scenario", "业务场景"),
        "col_load" => lang.t("Measured Load", "实测负载"),
        "col_success" => lang.t("Success Rate", "业务成功率"),
        "col_latency" => lang.t("Latency (P95)", "响应耗时 (P95)"),
        "col_cpu" => lang.t("CPU Peak", "CPU 峰值"),
        "col_mem" => lang.t("Memory Peak", "内存峰值"),
        "col_verdict" => lang.t("Verdict", "结论"),
        "v_ok" => lang.t("Verified", "稳定达标"),
        "v_capped" => lang.t("Ceiling / Capped", "探顶 / 受限"),
        "v_breach" => lang.t("Breached", "未达标"),
        "v_inconclusive" => lang.t("Inconclusive", "待复核"),
        "detail_toggle" => lang.t("Click to expand", "点击展开"),
        "detail_steps_lbl" => lang.t("Per-step P95", "分接口 P95"),
        "detail_bn_lbl" => lang.t("Hypotheses", "归因假设"),
        "detail_tuning_lbl" => lang.t("Tuning levers", "调优建议"),
        "scale_no_need" => lang.t("No Scaling Needed", "暂无需扩容"),
        "scale_watch" => lang.t("Monitor / Watch", "接近上限，按需扩容"),
        "scale_fix" => lang.t("Fix Bottleneck First", "优先排查瓶颈"),
        "footer" => lang.t(
            "Rendered offline from suite.json with zero external assets or scripts.",
            "本报告由 suite.json 离线渲染，无外部依赖或脚本。",
        ),
        _ => "",
    }
}

pub fn suite_default_heading(service: Option<&str>, lang: Lang) -> String {
    match (service, lang) {
        (Some(svc), Lang::En) => format!("{svc} Performance Test Executive Summary"),
        (Some(svc), Lang::Zh) => format!("{svc} 性能压测综合汇报"),
        (None, _) => suite_rpt("multi_service_title", lang).to_string(),
    }
}

pub fn suite_subline(
    env: &str,
    scenario_count: usize,
    quota: Option<(f64, f64)>,
    lang: Lang,
) -> String {
    let quota_str = match (quota, lang) {
        (Some((cpu, mem)), Lang::En) => format!(" · Per-instance quota {cpu:.1}C / {mem:.0} MiB"),
        (Some((cpu, mem)), Lang::Zh) => format!(" · 单实例配额 {cpu:.1} 核 / {mem:.0} MiB"),
        (None, _) => String::new(),
    };
    match lang {
        Lang::En => format!("Environment {env} · {scenario_count} scenario(s){quota_str}"),
        Lang::Zh => format!("环境 {env} · 覆盖 {scenario_count} 个压测场景{quota_str}"),
    }
}

pub fn suite_hero_title(status_key: &str, verified_n: usize, total_n: usize, lang: Lang) -> String {
    match (status_key, lang) {
        ("all_verified", Lang::En) => format!("All {total_n} scenarios verified stably"),
        ("all_verified", Lang::Zh) => format!("全部 {total_n} 个场景通过，运行平稳"),
        ("core_verified", Lang::En) => {
            format!("Core scenarios verified ({verified_n}/{total_n} stable)")
        }
        ("core_verified", Lang::Zh) => {
            format!("核心场景达标，整体运行平稳（{verified_n}/{total_n} 确立下界）")
        }
        ("bottlenecks", Lang::En) => "Bottlenecks detected — fix before scaling".to_string(),
        ("bottlenecks", Lang::Zh) => "发现性能瓶颈，需优先优化".to_string(),
        (_, Lang::En) => "Aggregated — review boundaries".to_string(),
        (_, Lang::Zh) => "汇总完成，待复核边界条件".to_string(),
    }
}

pub fn suite_hero_lead(status_key: &str, verified_n: usize, total_n: usize, lang: Lang) -> String {
    let other_n = total_n.saturating_sub(verified_n);
    match (status_key, lang) {
        ("all_verified", Lang::En) => {
            format!("All {total_n} scenario(s) established verified lower bounds with zero errors.")
        }
        ("all_verified", Lang::Zh) => {
            format!("全部 {total_n} 个场景均确立稳定下界、零异常。")
        }
        ("core_verified", Lang::En) => {
            format!("The remaining {other_n} tier(s) probed ceiling or hit pacing caps.")
        }
        ("core_verified", Lang::Zh) => {
            format!("其余 {other_n} 个档位用于极限探顶或发压受限。")
        }
        ("bottlenecks", Lang::En) => {
            "One or more scenarios breached criteria or recorded errors; resolve root causes before scaling.".to_string()
        }
        ("bottlenecks", Lang::Zh) => {
            "部分场景出现指标越线或请求失败，建议先定位并消除根因后再评估扩容。".to_string()
        }
        (_, Lang::En) => {
            format!("Aggregated {total_n} scenario(s) with incomplete verification boundaries; review disclosures below.")
        }
        (_, Lang::Zh) => {
            format!("共汇总 {total_n} 个场景，部分档位尚缺完整验证条件，请结合下方边界说明复核。")
        }
    }
}

pub fn suite_hero_desc(
    lead: &str,
    total_reqs: i64,
    ok_pct: &str,
    restarts: i64,
    cpu_txt: &str,
    mem_txt: &str,
    lang: Lang,
) -> String {
    match lang {
        Lang::En => format!(
            "{lead} Executed {total_reqs} total requests with {ok_pct} business success and {restarts} container restart(s); peak resources: CPU {cpu_txt}, Memory {mem_txt}."
        ),
        Lang::Zh => format!(
            "{lead}本轮累计完成 {total_reqs} 次业务请求，整体业务成功率 {ok_pct}，容器重启 {restarts} 次；全程资源峰值 CPU {cpu_txt}、内存 {mem_txt}。"
        ),
    }
}

pub fn suite_capacity_value(read_rps: Option<f64>, write_rps: Option<f64>, lang: Lang) -> String {
    match (read_rps, write_rps, lang) {
        (Some(r), Some(w), Lang::En) => format!("Read {r:.1} req/s · Write {w:.1} ops/s"),
        (Some(r), Some(w), Lang::Zh) => format!("读 {r:.1} 次/秒 · 写 {w:.1} 次/秒"),
        (Some(r), None, Lang::En) => format!("{r:.1} req/s ({:.0}/min)", r * 60.0),
        (Some(r), None, Lang::Zh) => format!("{r:.1} 次/秒（约 {:.0} 次/分钟）", r * 60.0),
        (None, Some(w), Lang::En) => format!("{w:.1} ops/s ({:.0}/min)", w * 60.0),
        (None, Some(w), Lang::Zh) => format!("{w:.1} 次/秒（约 {:.0} 次/分钟）", w * 60.0),
        (None, None, Lang::En) => "Pending verification".to_string(),
        (None, None, Lang::Zh) => "暂未确立下界".to_string(),
    }
}

pub fn suite_capacity_detail(
    base_rps: Option<f64>,
    prod_replicas: Option<u32>,
    user_rpm: Option<f64>,
    lang: Lang,
) -> String {
    let Some(rps) = base_rps else {
        return match lang {
            Lang::En => {
                "No verified_lower_bound tier yet; inspect technical details below.".to_string()
            }
            Lang::Zh => "当前尚无已确立下界的档位，请展开下方技术明细排查。".to_string(),
        };
    };
    let mut parts = Vec::new();
    let eff_rps = if let Some(rep) = prod_replicas {
        let scaled = rps * f64::from(rep);
        parts.push(match lang {
            Lang::En => format!(
                "Linear ref for {rep} replica(s): ~{scaled:.0} req/s (~{:.0}/min)",
                scaled * 60.0
            ),
            Lang::Zh => format!(
                "按 {rep} 实例线性参考：约 {scaled:.0} 次/秒（约 {:.0} 次/分钟）",
                scaled * 60.0
            ),
        });
        scaled
    } else {
        parts.push(match lang {
            Lang::En => format!(
                "Observed peak per tested topology: ~{:.0} ops/min",
                rps * 60.0
            ),
            Lang::Zh => format!("实测单套拓扑稳态约 {:.0} 次/分钟", rps * 60.0),
        });
        rps
    };
    if let Some(rpm) = user_rpm {
        let users = (eff_rps * 60.0 / rpm).floor().max(1.0);
        parts.push(match lang {
            Lang::En => format!("At {rpm:.1} ops/user/min: ~{users:.0} concurrent active users"),
            Lang::Zh => {
                format!("按人均 {rpm:.1} 次/分钟换算：约支撑 {users:.0} 人同时在线高频操作")
            }
        });
    }
    parts.join(match lang {
        Lang::En => "; ",
        Lang::Zh => "；",
    })
}

pub fn suite_resource_value(cpu_txt: &str, mem_txt: &str, lang: Lang) -> String {
    match lang {
        Lang::En => format!("CPU {cpu_txt} · Mem {mem_txt}"),
        Lang::Zh => format!("CPU {cpu_txt} · 内存 {mem_txt}"),
    }
}

pub fn suite_resource_detail(restarts: i64, oom: bool, lang: Lang) -> String {
    match (oom, lang) {
        (true, Lang::En) => {
            format!("OOM detected · {restarts} restart(s); raise memory limit or inspect heap.")
        }
        (true, Lang::Zh) => {
            format!("检测到 OOM · 重启 {restarts} 次；请优先排查内存溢出或调大内存限额。")
        }
        (false, Lang::En) => {
            format!("{restarts} restart(s) · no OOM observed across all scenarios.")
        }
        (false, Lang::Zh) => format!("全程 {restarts} 次重启 · 无 OOM 风险，内存运行平稳。"),
    }
}

pub fn suite_stability_detail(
    ok_pct: &str,
    failed_reqs: i64,
    scale_key: &str,
    lang: Lang,
) -> String {
    let advice = match (scale_key, lang) {
        ("no_need", Lang::En) => "Healthy headroom across verified scenarios; no scaling required now.",
        ("no_need", Lang::Zh) => "核心场景资源余量充足，现阶段无需扩容。",
        ("watch", Lang::En) => "Approaching CPU/memory ceiling under peak load; scale replicas horizontally as traffic grows.",
        ("watch", Lang::Zh) => "极限压测已接近单实例资源上限，后续业务增长时按需水平增加实例数即可。",
        (_, Lang::En) => "Resolve observed errors or saturation bottlenecks before expanding capacity.",
        (_, Lang::Zh) => "存在报错或瓶颈，请优先消除根因后再评估扩容。",
    };
    match lang {
        Lang::En => format!("Overall success {ok_pct} ({failed_reqs} failed). {advice}"),
        Lang::Zh => format!("综合业务成功率 {ok_pct}（失败 {failed_reqs} 次）。{advice}"),
    }
}

pub fn suite_row_load_sub(reqs: i64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{reqs} reqs"),
        Lang::Zh => format!("共 {reqs} 次"),
    }
}

pub fn suite_row_e2e_sub(e2e_ms: f64, lang: Lang) -> String {
    if e2e_ms >= 1000.0 {
        match lang {
            Lang::En => format!("E2E {:.2} s", e2e_ms / 1000.0),
            Lang::Zh => format!("完成 {:.2} s", e2e_ms / 1000.0),
        }
    } else {
        match lang {
            Lang::En => format!("E2E {e2e_ms:.0} ms"),
            Lang::Zh => format!("完成 {e2e_ms:.0} ms"),
        }
    }
}

pub fn suite_row_terminal_sub(succeeded: i64, accepted: i64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("E2E {succeeded}/{accepted}"),
        Lang::Zh => format!("终态 {succeeded}/{accepted}"),
    }
}

pub fn suite_cpu_cell(peak: Option<f64>, ratio: Option<f64>, lang: Lang) -> String {
    match (peak, ratio, lang) {
        (Some(c), Some(r), Lang::En) => format!("{c:.2}C ({:.1}%)", r * 100.0),
        (Some(c), Some(r), Lang::Zh) => format!("{c:.2} 核 ({:.1}%)", r * 100.0),
        (Some(c), None, Lang::En) => format!("{c:.2}C"),
        (Some(c), None, Lang::Zh) => format!("{c:.2} 核"),
        _ => "—".to_string(),
    }
}

pub fn suite_mem_cell(peak: Option<f64>, ratio: Option<f64>) -> String {
    match (peak, ratio) {
        (Some(m), Some(r)) => format!("{m:.0} MiB ({:.1}%)", r * 100.0),
        (Some(m), None) => format!("{m:.0} MiB"),
        _ => "—".to_string(),
    }
}

pub fn suite_details_summary(count: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!("Technical diagnosis & bottleneck details ({count} scenarios)"),
        Lang::Zh => format!("各场景技术诊断与瓶颈详情（共 {count} 项）"),
    }
}

pub fn suite_disclosure_isolation(zero_residue_n: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Isolation & zero residue: {zero_residue_n} write/async scenario(s) passed pre-flight misrouting guards, automatic cleanup, and zero-residue verification (remaining = 0)."
        ),
        Lang::Zh => format!(
            "隔离与数据归零：{zero_residue_n} 组写入/异步压测场景均通过防误路由校验、自动清理及残留归零核验（remaining = 0），对生产零影响。"
        ),
    }
}

pub fn suite_disclosure_mocked(mocked_n: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!(
            "Mocked dependency boundary: {mocked_n} scenario(s) include mocked external dependencies. Results measure this service and its real database/middleware capacity; production end-to-end latency also depends on real external platforms."
        ),
        Lang::Zh => format!(
            "模拟依赖边界：{mocked_n} 组场景包含外部依赖模拟桩。上述结论代表本服务及真实数据库的承载力，线上实际端到端完成耗时仍受真实外部依赖平台响应速度制约。"
        ),
    }
}

pub fn suite_disclosure_extrapolation(
    prod_replicas: Option<u32>,
    user_rpm: Option<f64>,
    lang: Lang,
) -> Option<String> {
    match (prod_replicas, user_rpm) {
        (None, None) => None,
        (Some(rep), Some(rpm)) => Some(match lang {
            Lang::En => format!(
                "Capacity & user estimate basis: linear reference for {rep} production replica(s) assuming {rpm:.1} operations/user/min. Actual multi-replica scaling should be confirmed with `lc compare --mode scaling`."
            ),
            Lang::Zh => format!(
                "容量与人数换算口径：按生产 {rep} 实例线性参考、人均 {rpm:.1} 次/分钟操作频次估算；多副本线性扩展系数建议结合 `lc compare --mode scaling` 实测确认。"
            ),
        }),
        (Some(rep), None) => Some(match lang {
            Lang::En => format!(
                "Replica scaling basis: linear reference for {rep} production replica(s) derived from single-topology measurements; shared downstream/DB bottlenecks may cap linear scaling."
            ),
            Lang::Zh => format!(
                "多实例折算口径：基于实测单套拓扑按生产 {rep} 实例线性参考估算，实际扩展系数受共享数据库与下游依赖上限约束。"
            ),
        }),
        (None, Some(rpm)) => Some(match lang {
            Lang::En => format!(
                "Concurrent user estimate basis: derived transparently from measured throughput assuming {rpm:.1} operations/user/min."
            ),
            Lang::Zh => format!(
                "并发人数换算口径：基于实测稳态吞吐，按人均 {rpm:.1} 次/分钟操作频次透明折算。"
            ),
        }),
    }
}

pub fn suite_hero_mock_note(lang: Lang) -> &'static str {
    lang.t(
        "Note: one or more scenarios use isolated mocked external dependencies; conclusions reflect this service's own capacity and cannot be extrapolated directly to real external platforms.",
        "说明：部分场景使用隔离模拟桩替代外部系统，结论反映本服务及数据库的真实承载力，不可直接外推至真实外部平台。",
    )
}

pub fn discover_reason_label(code: &str, lang: Lang) -> &'static str {
    match code {
        "completed_all_tiers" => lang.t("completed all planned tiers", "已完成全部阶梯"),
        "dry_run" => lang.t("dry-run validation only", "仅预演校验"),
        "host_cpu_guard" => lang.t(
            "host CPU backpressure guard tripped",
            "触发宿主机 CPU 反压熔断",
        ),
        "pod_memory_guard" => lang.t(
            "Pod memory backpressure guard tripped",
            "触发 Pod 内存反压熔断",
        ),
        "error_rate" => lang.t("HTTP error rate guard tripped", "触发 HTTP 错误率熔断"),
        "latency_p95" => lang.t("P95 latency guard tripped", "触发 P95 延迟熔断"),
        "terminal_failure_rate" => lang.t(
            "async terminal failure guard tripped",
            "触发异步终态失败率熔断",
        ),
        "throughput_shortfall" => lang.t(
            "achieved throughput fell behind target",
            "实测吞吐低于目标速率（达到饱和）",
        ),
        "latency_knee" => lang.t(
            "P95 latency spiked past knee threshold",
            "P95 延迟跨越拐点阈值",
        ),
        "stop_file" => lang.t("stopped via stop file", "通过停测文件停止"),
        "user_cancelled" => lang.t("cancelled by user", "用户主动取消"),
        "metrics_stale" => lang.t("metrics went stale", "指标长时间无更新"),
        _ => lang.t("stopped by safety guard", "触发安全停测"),
    }
}

pub fn discover_tier_health_label(health: &str, lang: Lang) -> &'static str {
    match health {
        "healthy" => lang.t("Healthy", "健康"),
        "degraded" => lang.t("Degraded (Knee)", "退化（拐点）"),
        "breached" => lang.t("Breached (Stopped)", "熔断（已停测）"),
        "planned" => lang.t("Planned (Dry-Run)", "已规划（预演）"),
        _ => lang.t("Unknown", "未知"),
    }
}

pub fn discover_status_label(status: &str, lang: Lang) -> &'static str {
    match status {
        "knee_detected" => lang.t("Knee Detected", "已定位饱和拐点"),
        "ceiling_not_reached" => lang.t("Ceiling Not Reached", "未触达上限"),
        "breached_at_first_tier" => lang.t("Breached at Tier 1", "首阶梯即熔断"),
        "dry-run" => lang.t("Dry-Run", "预演模式"),
        _ => lang.t("Completed", "已完成"),
    }
}

pub fn disc_rpt(key: &str, lang: Lang) -> &'static str {
    match key {
        "subtitle" => lang.t("Stepped Capacity Discovery", "阶梯摸顶容量报告"),
        "hero_kicker" => lang.t("CAPACITY DISCOVERY SUMMARY", "阶梯容量摸顶结论"),
        "card1_label" => lang.t("Sweet Spot (Safe Capacity)", "甜蜜点（推荐安全容量）"),
        "card2_label" => lang.t("Saturation Knee", "饱和拐点"),
        "card3_label" => lang.t("QPS / TPS Mapping", "QPS / 业务 TPS 换算"),
        "curves_h" => lang.t(
            "Stepped Capacity & Backpressure Curves",
            "阶梯吞吐延迟与资源反压曲线",
        ),
        "tp_chart_h" => lang.t(
            "Achieved RPS (teal) vs. P95 Latency ms (amber)",
            "实测吞吐 RPS（青）与 P95 延迟 ms（琥珀）",
        ),
        "res_chart_h" => lang.t(
            "Host CPU % (red) & Pod Memory % (blue)",
            "宿主机 CPU %（红）与 Pod 内存 %（蓝）",
        ),
        "sizing_h" => lang.t(
            "Kubernetes Capacity & Resource Sizing Summary",
            "Kubernetes 容量核定与资源配置建议",
        ),
        "sz_profile" => lang.t("Profile", "配置档位"),
        "sz_replicas" => lang.t("Replicas", "副本数"),
        "sz_cpu_req" => lang.t("CPU Request", "CPU Request"),
        "sz_cpu_lim" => lang.t("CPU Limit", "CPU Limit"),
        "sz_mem_req" => lang.t("Mem Request", "内存 Request"),
        "sz_mem_lim" => lang.t("Mem Limit", "内存 Limit"),
        "sz_capacity" => lang.t("Est. Safe Capacity", "预估安全容量"),
        "sz_single" => lang.t("Observed Single-Replica Basis", "单副本实测基线"),
        "sz_single_note" => lang.t(
            "Direct measurement from verified sweet spot",
            "来自实测甜蜜点阶梯的直接观测值",
        ),
        "sz_ha" => lang.t("Daily HA Baseline", "日常高可用基线"),
        "sz_ha_note" => lang.t(
            "2+ replica resilience with headroom",
            "至少双副本容灾并保留安全余量",
        ),
        "sz_hpa" => lang.t("HPA Peak Envelope", "高峰期弹性包络（HPA）"),
        "sz_hpa_note" => lang.t(
            "Auto-scale target CPU utilization",
            "按目标 CPU 利用率自动弹性扩容",
        ),
        "tiers_h" => lang.t("Stepped Tier Breakdown", "各阶梯压测明细"),
        "col_tier" => lang.t("Tier", "阶梯"),
        "col_target_rps" => lang.t("Target RPS", "目标 RPS"),
        "col_achieved_rps" => lang.t("Achieved RPS", "实测 RPS"),
        "col_error_pct" => lang.t("Error %", "错误率"),
        "col_p50" => lang.t("P50 (ms)", "P50 (ms)"),
        "col_p95" => lang.t("P95 (ms)", "P95 (ms)"),
        "col_p99" => lang.t("P99 (ms)", "P99 (ms)"),
        "col_host_cpu" => lang.t("Host CPU", "宿主机 CPU"),
        "col_pod_mem" => lang.t("Pod Mem", "Pod 内存"),
        "col_health" => lang.t("Health", "健康状态"),
        "col_reason" => lang.t("Reason", "停阶 / 拐点原因"),
        "legend_sweet" => lang.t("Sweet Spot", "甜蜜点"),
        "legend_knee" => lang.t("Saturation Knee", "饱和拐点"),
        "legend_guard" => lang.t("Guard Limit", "反压阈值"),
        "no_data" => lang.t("No telemetry samples recorded", "未采集到曲线数据"),
        "footer" => lang.t(
            "Self-contained zero-JS offline HTML report generated by LoadCompass.",
            "本报告由 LoadCompass 生成，纯离线零 JS 单文件，可安全归档与评审。",
        ),
        "disc_id" => lang.t("Discovery ID", "摸顶批次"),
        "none" => lang.t("Not Reached", "未触发"),
        "disclosure_prefix" => lang.t(
            "Boundary disclosure: mocked dependencies in this discovery run (",
            "边界披露：本次摸顶压测包含 Mock 依赖（",
        ),
        "disclosure_suffix" => lang.t(
            ") cannot be extrapolated to unverified production downstream capacity.",
            "），不可将其直接外推为真实生产下游容量。",
        ),
        _ => "",
    }
}

pub fn discovery_markdown_lang(doc: &Value, lang: Lang) -> String {
    let target = &doc["target"];
    let service = target["service"].as_str().unwrap_or("unknown");
    let env = target["environment"].as_str().unwrap_or("unknown");
    let rev = target["revision"].as_str().unwrap_or("unknown");
    let scenario = doc["scenario"].as_str().unwrap_or("unknown");
    let level = doc["level"].as_str().unwrap_or("L1");
    let status = doc["status"].as_str().unwrap_or("unknown");
    let stop_reason = doc["stop_reason"].as_str().unwrap_or("completed_all_tiers");

    let mut lines = vec![
        lang.t(
            "# LoadCompass Stepped Ceiling Discovery",
            "# LoadCompass 阶梯摸顶压测报告",
        )
        .to_string(),
        String::new(),
        match lang {
            Lang::En => format!(
                "- Target: `{service}` (`{env}`, `{rev}`) · Level: `{level}` · Scenario: `{scenario}`"
            ),
            Lang::Zh => format!(
                "- 目标：`{service}`（环境 `{env}`，版本 `{rev}`）· 分级：`{level}` · 场景：`{scenario}`"
            ),
        },
        match lang {
            Lang::En => format!(
                "- Status: **{status}** ({})",
                discover_reason_label(stop_reason, lang)
            ),
            Lang::Zh => format!(
                "- 状态：**{status}**（{}）",
                discover_reason_label(stop_reason, lang)
            ),
        },
    ];

    if let Some(ss) = doc.get("sweet_spot").filter(|v| v.is_object()) {
        let rate = ss["target_rps"].as_f64().unwrap_or(0.0);
        let ach = ss["achieved_rps"].as_f64().unwrap_or(0.0);
        let p95 = ss["p95_ms"].as_f64().unwrap_or(0.0);
        lines.push(match lang {
            Lang::En => format!(
                "- **Sweet Spot**: tier `{}` · target `{rate:.1}` req/s · achieved `{ach:.1}` req/s · P95 `{p95:.1}` ms",
                ss["tier"].as_u64().unwrap_or(0)
            ),
            Lang::Zh => format!(
                "- **甜蜜点（推荐安全容量）**：第 `{}` 阶梯 · 目标 `{rate:.1}` req/s · 实测 `{ach:.1}` req/s · P95 `{p95:.1}` ms",
                ss["tier"].as_u64().unwrap_or(0)
            ),
        });
    }
    if let Some(kn) = doc.get("saturation_knee").filter(|v| v.is_object()) {
        let rate = kn["target_rps"].as_f64().unwrap_or(0.0);
        let ach = kn["achieved_rps"].as_f64().unwrap_or(0.0);
        let reason = kn["knee_reason"].as_str().unwrap_or("unknown");
        lines.push(match lang {
            Lang::En => format!(
                "- **Saturation Knee**: tier `{}` · target `{rate:.1}` req/s · achieved `{ach:.1}` req/s · reason: {}",
                kn["tier"].as_u64().unwrap_or(0),
                discover_reason_label(reason, lang)
            ),
            Lang::Zh => format!(
                "- **饱和拐点**：第 `{}` 阶梯 · 目标 `{rate:.1}` req/s · 实测 `{ach:.1}` req/s · 原因：{}",
                kn["tier"].as_u64().unwrap_or(0),
                discover_reason_label(reason, lang)
            ),
        });
    }

    lines.push(String::new());
    lines.push(lang.t("## Stepped Tiers", "## 阶梯压测明细").to_string());
    lines.push(String::new());
    lines.push(
        lang.t(
            "| Tier | Target RPS | Achieved RPS | Error % | P50 (ms) | P95 (ms) | Host CPU | Pod Mem | Health | Reason |",
            "| 阶梯 | 目标 RPS | 实测 RPS | 错误率 | P50 (ms) | P95 (ms) | 宿主机 CPU | Pod 内存 | 状态 | 原因 |",
        )
        .to_string(),
    );
    lines.push("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |".into());
    for t in doc["tiers"].as_array().into_iter().flatten() {
        let tier = t["tier"].as_u64().unwrap_or(0);
        let target_rps = t["target_rps"].as_f64().unwrap_or(0.0);
        let achieved_rps = t["achieved_rps"]
            .as_f64()
            .map(|v| format!("{v:.1}"))
            .unwrap_or_else(|| "—".into());
        let err_pct = t["error_rate"]
            .as_f64()
            .map(|v| format!("{:.2}%", v * 100.0))
            .unwrap_or_else(|| "—".into());
        let p50 = t["p50_ms"]
            .as_f64()
            .map(|v| format!("{v:.1}"))
            .unwrap_or_else(|| "—".into());
        let p95 = t["p95_ms"]
            .as_f64()
            .map(|v| format!("{v:.1}"))
            .unwrap_or_else(|| "—".into());
        let host_cpu = t["peak_host_cpu_ratio"]
            .as_f64()
            .map(|v| format!("{:.1}%", v * 100.0))
            .unwrap_or_else(|| "—".into());
        let pod_mem = t["peak_pod_memory_ratio"]
            .as_f64()
            .map(|v| format!("{:.1}%", v * 100.0))
            .unwrap_or_else(|| "—".into());
        let health = discover_tier_health_label(t["health"].as_str().unwrap_or("unknown"), lang);
        let reason = t["knee_reason"]
            .as_str()
            .map(|r| discover_reason_label(r, lang))
            .unwrap_or("—");
        lines.push(format!(
            "| {tier} | {target_rps:.1} | {achieved_rps} | {err_pct} | {p50} | {p95} | {host_cpu} | {pod_mem} | {health} | {reason} |"
        ));
    }

    if let Some(sizing) = doc.get("sizing_basis").filter(|v| v.is_object()) {
        lines.push(String::new());
        lines.push(
            lang.t(
                "## Capacity & Kubernetes Sizing Basis",
                "## 容量换算与 Kubernetes 资源配置建议",
            )
            .to_string(),
        );
        lines.push(String::new());
        if let Some(sr) = sizing["single_replica_sweet_spot_rps"].as_f64() {
            lines.push(match lang {
                Lang::En => format!("- Single-replica verified sweet spot: **{sr:.1} req/s**"),
                Lang::Zh => format!("- 单副本实测甜蜜点容量：**{sr:.1} req/s**"),
            });
        }
        if let Some(ha) = sizing
            .get("recommended_ha_baseline")
            .filter(|v| v.is_object())
        {
            lines.push(match lang {
                Lang::En => format!(
                    "- Recommended HA Daily Baseline: **{} replicas** · requests `{}` CPU / `{}` MiB · limits `{}` CPU / `{}` MiB",
                    ha["replicas"].as_i64().unwrap_or(2),
                    ha["cpu_request_cores"].as_f64().unwrap_or(0.5),
                    ha["memory_request_mib"].as_i64().unwrap_or(512),
                    ha["cpu_limit_cores"].as_f64().unwrap_or(2.0),
                    ha["memory_limit_mib"].as_i64().unwrap_or(1024),
                ),
                Lang::Zh => format!(
                    "- 推荐日常高可用基线：**{} 副本** · requests `{}` 核 / `{}` MiB · limits `{}` 核 / `{}` MiB",
                    ha["replicas"].as_i64().unwrap_or(2),
                    ha["cpu_request_cores"].as_f64().unwrap_or(0.5),
                    ha["memory_request_mib"].as_i64().unwrap_or(512),
                    ha["cpu_limit_cores"].as_f64().unwrap_or(2.0),
                    ha["memory_limit_mib"].as_i64().unwrap_or(1024),
                ),
            });
        }
        if let Some(hpa) = sizing.get("recommended_hpa_peak").filter(|v| v.is_object()) {
            lines.push(match lang {
                Lang::En => format!(
                    "- Recommended HPA Peak Envelope: **{}–{} replicas** (CPU target `{}%`)",
                    hpa["min_replicas"].as_i64().unwrap_or(2),
                    hpa["max_replicas"].as_i64().unwrap_or(4),
                    hpa["target_cpu_utilization_pct"].as_i64().unwrap_or(65),
                ),
                Lang::Zh => format!(
                    "- 推荐高峰期弹性包络（HPA）：**{}–{} 副本**（CPU 目标利用率 `{}%`）",
                    hpa["min_replicas"].as_i64().unwrap_or(2),
                    hpa["max_replicas"].as_i64().unwrap_or(4),
                    hpa["target_cpu_utilization_pct"].as_i64().unwrap_or(65),
                ),
            });
        }
        if let Some(mocked) = sizing["mocked_dependencies"].as_array() {
            if !mocked.is_empty() {
                let names: Vec<&str> = mocked.iter().filter_map(|v| v.as_str()).collect();
                lines.push(match lang {
                    Lang::En => format!(
                        "- **Boundary Disclosure**: mocked dependencies in this run ({}) cannot be extrapolated to unverified production downstream capacity.",
                        names.join(", ")
                    ),
                    Lang::Zh => format!(
                        "- **边界披露**：本次压测包含 Mock 依赖（{}），严禁将其结果外推为真实生产下游容量。",
                        names.join("、")
                    ),
                });
            }
        }
    }

    lines.join("\n")
}
