use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::observations::{require, InputError, Result};
use crate::prometheus::{escape_promql_regex, grid_series, round_series};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalKind {
    Middleware,
    Runtime,
    Gateway,
}

impl SignalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SignalKind::Middleware => "middleware",
            SignalKind::Runtime => "runtime",
            SignalKind::Gateway => "gateway",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalAggregation {
    Peak,
    Min,
    Delta,
}

impl SignalAggregation {
    pub fn as_str(self) -> &'static str {
        match self {
            SignalAggregation::Peak => "peak",
            SignalAggregation::Min => "min",
            SignalAggregation::Delta => "delta",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThresholdOp {
    Gte,
    Lte,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignalThreshold {
    pub op: ThresholdOp,
    pub value: f64,
    /// Optional companion signal that must exceed `min_activity` before flagging
    /// (prevents false low-hit-ratio alarms during idle traffic).
    #[serde(default)]
    pub min_activity_signal: Option<String>,
    #[serde(default)]
    pub min_activity: Option<f64>,
    /// When true, ignores high peak values if the same signal is actively draining
    /// (delta < 0 over the load window).
    #[serde(default)]
    pub require_non_negative_delta: bool,
    /// Optional companion signal that must be >= `min_companion_value` (or absent)
    /// to avoid noisy triggers (for example fragmentation on tiny memory footprints).
    #[serde(default)]
    pub min_companion_signal: Option<String>,
    #[serde(default)]
    pub min_companion_value: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignalSpec {
    pub name: String,
    pub label: String,
    #[serde(default = "default_unit")]
    pub unit: String,
    pub promql: String,
    #[serde(default)]
    pub required_metrics: Vec<String>,
    #[serde(default = "default_aggregation")]
    pub aggregation: SignalAggregation,
    #[serde(default)]
    pub threshold: Option<SignalThreshold>,
    #[serde(default)]
    pub clamp01: bool,
}

fn default_unit() -> String {
    "count".into()
}

fn default_aggregation() -> SignalAggregation {
    SignalAggregation::Peak
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignalProfile {
    pub schema: u32,
    pub kind: SignalKind,
    pub engine: String,
    pub category: String,
    #[serde(default)]
    pub deployment_hints: Vec<String>,
    #[serde(default)]
    pub detect_metrics: Vec<String>,
    #[serde(default)]
    pub advice: String,
    #[serde(default)]
    pub typical_knobs: String,
    pub signals: Vec<SignalSpec>,
}

/// Validate a declarative signal profile (built-in or user-supplied JSON).
/// Enforces environment-agnostic `{{scope}}` scoping, rejects credential-like
/// tokens or control characters in PromQL templates, and bounds field sizes.
pub fn validate_signal_profile(profile: &SignalProfile) -> Result<()> {
    require(profile.schema == 1, "signal profile schema must be 1")?;
    let valid_ident = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    require(
        valid_ident(&profile.engine),
        "signal profile engine must be 1..=64 ASCII [A-Za-z0-9._-] characters",
    )?;
    require(
        valid_ident(&profile.category),
        "signal profile category must be 1..=64 ASCII [A-Za-z0-9._-] characters",
    )?;
    require(
        !profile.signals.is_empty() && profile.signals.len() <= 32,
        "signal profile must declare between 1 and 32 signals",
    )?;
    require(
        profile.advice.len() <= 600 && profile.typical_knobs.len() <= 600,
        "signal profile advice/typical_knobs must be <= 600 bytes",
    )?;

    const FORBIDDEN_PROMQL_TOKENS: [&str; 8] = [
        "password",
        "passwd",
        "secret",
        "token",
        "authorization",
        "apikey",
        "api_key",
        "credential",
    ];
    let mut seen_names: HashSet<&str> = HashSet::new();
    for sig in &profile.signals {
        require(
            !sig.name.is_empty()
                && sig.name.len() <= 64
                && sig
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
            &format!(
                "signal '{}' name must use lowercase ASCII [a-z0-9_] (1..=64 chars)",
                sig.name
            ),
        )?;
        require(
            seen_names.insert(sig.name.as_str()),
            &format!("duplicate signal name '{}' in profile", sig.name),
        )?;
        require(
            !sig.label.trim().is_empty() && sig.label.len() <= 120,
            &format!("signal '{}' label must be 1..=120 bytes", sig.name),
        )?;
        require(
            !sig.unit.trim().is_empty() && sig.unit.len() <= 32,
            &format!("signal '{}' unit must be 1..=32 bytes", sig.name),
        )?;
        require(
            !sig.promql.trim().is_empty() && sig.promql.len() <= 512,
            &format!("signal '{}' promql must be 1..=512 bytes", sig.name),
        )?;
        require(
            sig.promql.contains("{{scope}}"),
            &format!(
                "signal '{}' promql must contain {{{{scope}}}} to prevent unscoped queries",
                sig.name
            ),
        )?;
        require(
            !sig.promql
                .chars()
                .any(|c| matches!(c, '\n' | '\r' | '\0' | ';' | '`')),
            &format!(
                "signal '{}' promql contains forbidden control or separator characters",
                sig.name
            ),
        )?;
        let low = sig.promql.to_ascii_lowercase();
        for tok in FORBIDDEN_PROMQL_TOKENS {
            require(
                !low.contains(tok),
                &format!(
                    "signal '{}' promql contains forbidden credential-like token '{tok}'",
                    sig.name
                ),
            )?;
        }
        if let Some(th) = &sig.threshold {
            require(
                th.value.is_finite(),
                &format!("signal '{}' threshold value must be finite", sig.name),
            )?;
        }
    }
    Ok(())
}

/// Load and strictly validate a user-provided declarative signal profile JSON file.
pub fn load_signal_profile(path: &Path) -> Result<SignalProfile> {
    require(
        path.is_file(),
        &format!("signal profile file not found: {}", path.display()),
    )?;
    let raw = fs::read_to_string(path).map_err(|e| {
        InputError(format!(
            "failed to read signal profile {}: {e}",
            path.display()
        ))
    })?;
    let profile: SignalProfile = serde_json::from_str(&raw).map_err(|e| {
        InputError(format!(
            "invalid signal profile JSON {}: {e}",
            path.display()
        ))
    })?;
    validate_signal_profile(&profile)?;
    Ok(profile)
}

/// Built-in declarative signal profiles for common cloud-native middleware & gateways.
/// Uses environment-agnostic `{{scope}}` placeholders so profiles work identically on
/// Kubernetes, bare-metal Linux, VMs, and Docker/Compose Prometheus targets.
pub fn builtin_signal_profiles() -> Vec<SignalProfile> {
    vec![
        // 1. Elasticsearch / OpenSearch (`elasticsearch_exporter`)
        SignalProfile {
            schema: 1,
            kind: SignalKind::Middleware,
            engine: "elasticsearch".into(),
            category: "search".into(),
            deployment_hints: vec!["elastic".into(), "es".into(), "opensearch".into()],
            detect_metrics: vec![
                "elasticsearch_thread_pool_rejected_count".into(),
                "elasticsearch_jvm_memory_used_bytes".into(),
                "elasticsearch_indices_search_query_time_seconds".into(),
                "elasticsearch_cluster_health_status".into(),
            ],
            advice: "Inspect search/write thread-pool rejections, JVM heap GC pressure, slow queries/aggregations, and shard balance before scaling client Pods.".into(),
            typical_knobs: "Shard count & routing, bulk batch size, refresh_interval, fielddata/circuit-breaker limits, query filter caching, and ES heap sizing (<=50% RAM)".into(),
            signals: vec![
                SignalSpec {
                    name: "thread_pool_rejected_per_sec".into(),
                    label: "Thread-pool rejections".into(),
                    unit: "/s".into(),
                    promql: "sum(rate(elasticsearch_thread_pool_rejected_count{{{scope}}}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["elasticsearch_thread_pool_rejected_count".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 1.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "jvm_heap_used_ratio".into(),
                    label: "JVM heap used".into(),
                    unit: "ratio".into(),
                    promql: "max(elasticsearch_jvm_memory_used_bytes{{{scope}},area=\"heap\"}{{member_filter}}) / (max(elasticsearch_jvm_memory_max_bytes{{{scope}},area=\"heap\"}{{member_filter}}) > 0)".into(),
                    required_metrics: vec![
                        "elasticsearch_jvm_memory_used_bytes".into(),
                        "elasticsearch_jvm_memory_max_bytes".into(),
                    ],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.85,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
                SignalSpec {
                    name: "search_query_latency_ms".into(),
                    label: "Search latency".into(),
                    unit: "ms".into(),
                    promql: "1000 * sum(rate(elasticsearch_indices_search_query_time_seconds{{{scope}}}[{{rate_window}}]){{member_filter}}) / (sum(rate(elasticsearch_indices_search_query_total{{{scope}}}[{{rate_window}}]){{member_filter}}) > 0)".into(),
                    required_metrics: vec![
                        "elasticsearch_indices_search_query_time_seconds".into(),
                        "elasticsearch_indices_search_query_total".into(),
                    ],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 200.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "indexing_latency_ms".into(),
                    label: "Indexing latency".into(),
                    unit: "ms".into(),
                    promql: "1000 * sum(rate(elasticsearch_indices_indexing_index_time_seconds_total{{{scope}}}[{{rate_window}}]){{member_filter}}) / (sum(rate(elasticsearch_indices_indexing_index_total{{{scope}}}[{{rate_window}}]){{member_filter}}) > 0)".into(),
                    required_metrics: vec![
                        "elasticsearch_indices_indexing_index_time_seconds_total".into(),
                        "elasticsearch_indices_indexing_index_total".into(),
                    ],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 100.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "cluster_unhealthy".into(),
                    label: "Unhealthy cluster".into(),
                    unit: "count".into(),
                    promql: "sum(elasticsearch_cluster_health_status{{{scope}},color=~\"red|yellow\"}{{member_filter}})".into(),
                    required_metrics: vec!["elasticsearch_cluster_health_status".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 1.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
            ],
        },
        // 2. MongoDB (`mongodb_exporter`)
        SignalProfile {
            schema: 1,
            kind: SignalKind::Middleware,
            engine: "mongodb".into(),
            category: "nosql".into(),
            deployment_hints: vec!["mongo".into()],
            detect_metrics: vec![
                "mongodb_ss_connections".into(),
                "mongodb_ss_globalLock_currentQueue".into(),
                "mongodb_ss_wt_cache_tracked_dirty_bytes_in_the_cache".into(),
            ],
            advice: "Inspect MongoDB collection scans, missing compound indexes, WiredTiger dirty-cache eviction stalls, and global lock queue waits before scaling application workers.".into(),
            typical_knobs: "Compound indexes (explain executionStats), WiredTiger cacheSizeGB, writeConcern/readPreference, and client connection pool maxPoolSize".into(),
            signals: vec![
                SignalSpec {
                    name: "connections_active_ratio".into(),
                    label: "Active connections".into(),
                    unit: "ratio".into(),
                    promql: "sum(mongodb_ss_connections{{{scope}},conn_type=\"current\"}{{member_filter}}) / ((sum(mongodb_ss_connections{{{scope}},conn_type=\"current\"}{{member_filter}}) + sum(mongodb_ss_connections{{{scope}},conn_type=\"available\"}{{member_filter}})) > 0)".into(),
                    required_metrics: vec!["mongodb_ss_connections".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.85,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
                SignalSpec {
                    name: "queued_ops".into(),
                    label: "Queued operations".into(),
                    unit: "count".into(),
                    promql: "sum(mongodb_ss_globalLock_currentQueue{{{scope}}}{{member_filter}})".into(),
                    required_metrics: vec!["mongodb_ss_globalLock_currentQueue".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 10.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "wt_cache_dirty_ratio".into(),
                    label: "WiredTiger dirty cache".into(),
                    unit: "ratio".into(),
                    promql: "sum(mongodb_ss_wt_cache_tracked_dirty_bytes_in_the_cache{{{scope}}}{{member_filter}}) / (sum(mongodb_ss_wt_cache_maximum_bytes_configured{{{scope}}}{{member_filter}}) > 0)".into(),
                    required_metrics: vec![
                        "mongodb_ss_wt_cache_tracked_dirty_bytes_in_the_cache".into(),
                        "mongodb_ss_wt_cache_maximum_bytes_configured".into(),
                    ],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.20,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
                SignalSpec {
                    name: "page_faults_per_sec".into(),
                    label: "Page faults".into(),
                    unit: "/s".into(),
                    promql: "sum(rate(mongodb_ss_extra_info_page_faults{{{scope}}}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["mongodb_ss_extra_info_page_faults".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 50.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
            ],
        },
        // 3. Memcached (`memcached_exporter`)
        SignalProfile {
            schema: 1,
            kind: SignalKind::Middleware,
            engine: "memcached".into(),
            category: "cache".into(),
            deployment_hints: vec!["memcached".into(), "memcache".into()],
            detect_metrics: vec![
                "memcached_commands_total".into(),
                "memcached_items_evicted_total".into(),
                "memcached_current_bytes".into(),
            ],
            advice: "Inspect Memcached slab memory limit, item evictions, cache miss ratio, and max connections before scaling upstream services.".into(),
            typical_knobs: "Memcached -m memory limit, slab growth factor (-f), key TTL / singleflight protection, and connection limit (-c)".into(),
            signals: vec![
                SignalSpec {
                    name: "hit_ratio".into(),
                    label: "Hit ratio".into(),
                    unit: "ratio".into(),
                    promql: "sum(rate(memcached_commands_total{{{scope}},command=\"get\",status=\"hit\"}[{{rate_window}}]){{member_filter}}) / ((sum(rate(memcached_commands_total{{{scope}},command=\"get\",status=\"hit\"}[{{rate_window}}]){{member_filter}}) + sum(rate(memcached_commands_total{{{scope}},command=\"get\",status=\"miss\"}[{{rate_window}}]){{member_filter}})) > 0)".into(),
                    required_metrics: vec!["memcached_commands_total".into()],
                    aggregation: SignalAggregation::Min,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Lte,
                        value: 0.80,
                        min_activity_signal: Some("ops_per_sec".into()),
                        min_activity: Some(10.0),
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
                SignalSpec {
                    name: "evicted_items_per_sec".into(),
                    label: "Evictions".into(),
                    unit: "/s".into(),
                    promql: "sum(rate(memcached_items_evicted_total{{{scope}}}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["memcached_items_evicted_total".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 1.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "memory_used_ratio".into(),
                    label: "Memory used".into(),
                    unit: "ratio".into(),
                    promql: "sum(memcached_current_bytes{{{scope}}}{{member_filter}}) / (sum(memcached_limit_bytes{{{scope}}}{{member_filter}}) > 0)".into(),
                    required_metrics: vec![
                        "memcached_current_bytes".into(),
                        "memcached_limit_bytes".into(),
                    ],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.85,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
                SignalSpec {
                    name: "connections_ratio".into(),
                    label: "Connections".into(),
                    unit: "ratio".into(),
                    promql: "sum(memcached_current_connections{{{scope}}}{{member_filter}}) / (sum(memcached_max_connections{{{scope}}}{{member_filter}}) > 0)".into(),
                    required_metrics: vec![
                        "memcached_current_connections".into(),
                        "memcached_max_connections".into(),
                    ],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.85,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
                SignalSpec {
                    name: "ops_per_sec".into(),
                    label: "Commands".into(),
                    unit: "/s".into(),
                    promql: "sum(rate(memcached_commands_total{{{scope}}}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["memcached_commands_total".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: None,
                    clamp01: false,
                },
            ],
        },
        // 4. NGINX Ingress / Gateway (`nginx_ingress_controller_*`)
        SignalProfile {
            schema: 1,
            kind: SignalKind::Gateway,
            engine: "nginx-ingress".into(),
            category: "gateway".into(),
            deployment_hints: vec!["nginx".into(), "ingress".into(), "gateway".into()],
            detect_metrics: vec![
                "nginx_ingress_controller_requests".into(),
                "nginx_ingress_controller_nginx_process_connections".into(),
                "nginx_ingress_controller_upstream_response_duration_seconds_sum".into(),
            ],
            advice: "Inspect NGINX Ingress/gateway 5xx upstream errors, 429 rate-limit rejections, keep-alive pools, and upstream timeouts.".into(),
            typical_knobs: "upstream-keepalive-connections, limit-rps/burst, proxy-connect/read-timeout, and gateway worker_connections".into(),
            signals: vec![
                SignalSpec {
                    name: "requests_per_sec".into(),
                    label: "requests/s".into(),
                    unit: "/s".into(),
                    promql: "sum(rate(nginx_ingress_controller_requests{{{scope}}}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["nginx_ingress_controller_requests".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: None,
                    clamp01: false,
                },
                SignalSpec {
                    name: "active_connections".into(),
                    label: "active connections".into(),
                    unit: "conns".into(),
                    promql: "sum(nginx_ingress_controller_nginx_process_connections{{{scope}},state=\"active\"}{{member_filter}})".into(),
                    required_metrics: vec!["nginx_ingress_controller_nginx_process_connections".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: None,
                    clamp01: false,
                },
                SignalSpec {
                    name: "upstream_5xx_ratio".into(),
                    label: "5xx error ratio".into(),
                    unit: "ratio".into(),
                    promql: "sum(rate(nginx_ingress_controller_requests{{{scope}},status=~\"5..\"}[{{rate_window}}]){{member_filter}}) / (sum(rate(nginx_ingress_controller_requests{{{scope}}}[{{rate_window}}]){{member_filter}}) > 0)".into(),
                    required_metrics: vec!["nginx_ingress_controller_requests".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.01,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
                SignalSpec {
                    name: "rate_limited_429_per_sec".into(),
                    label: "429 rate-limited".into(),
                    unit: "/s".into(),
                    promql: "sum(rate(nginx_ingress_controller_requests{{{scope}},status=\"429\"}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["nginx_ingress_controller_requests".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 1.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
            ],
        },
        // 5. Envoy / Istio Gateway (`envoy_cluster_*`)
        SignalProfile {
            schema: 1,
            kind: SignalKind::Gateway,
            engine: "envoy".into(),
            category: "gateway".into(),
            deployment_hints: vec!["envoy".into(), "istio".into(), "gateway".into()],
            detect_metrics: vec![
                "envoy_cluster_upstream_rq_pending_overflow".into(),
                "envoy_cluster_upstream_rq_pending_active".into(),
                "envoy_cluster_upstream_rq_xx".into(),
            ],
            advice: "Inspect Envoy circuit-breaker overflow (max_pending_requests / max_connections), upstream 5xx responses, and outlier detection.".into(),
            typical_knobs: "Envoy circuit_breakers (max_connections, max_pending_requests, max_requests), upstream_idle_timeout, and retry budgets".into(),
            signals: vec![
                SignalSpec {
                    name: "upstream_overflow_per_sec".into(),
                    label: "Circuit-breaker overflow".into(),
                    unit: "/s".into(),
                    promql: "sum(rate(envoy_cluster_upstream_rq_pending_overflow{{{scope}}}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["envoy_cluster_upstream_rq_pending_overflow".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 1.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "upstream_pending_active".into(),
                    label: "Pending upstream requests".into(),
                    unit: "count".into(),
                    promql: "sum(envoy_cluster_upstream_rq_pending_active{{{scope}}}{{member_filter}})".into(),
                    required_metrics: vec!["envoy_cluster_upstream_rq_pending_active".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 20.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "upstream_5xx_ratio".into(),
                    label: "Upstream 5xx ratio".into(),
                    unit: "ratio".into(),
                    promql: "sum(rate(envoy_cluster_upstream_rq_xx{{{scope}},envoy_response_code_class=\"5\"}[{{rate_window}}]){{member_filter}}) / (sum(rate(envoy_cluster_upstream_rq_xx{{{scope}}}[{{rate_window}}]){{member_filter}}) > 0)".into(),
                    required_metrics: vec!["envoy_cluster_upstream_rq_xx".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.01,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
            ],
        },
        // 6. Go Runtime (`go_*`)
        SignalProfile {
            schema: 1,
            kind: SignalKind::Runtime,
            engine: "go".into(),
            category: "runtime".into(),
            deployment_hints: vec![],
            detect_metrics: vec![
                "go_gc_duration_seconds_sum".into(),
                "go_goroutines".into(),
            ],
            advice: "Inspect Go GC pause ratio (GOGC/GOMEMLIMIT, allocation hotspots via pprof alloc_space) and goroutine growth/leaks (pprof goroutine dump).".into(),
            typical_knobs: "GOMAXPROCS vs container CPU limit, GOMEMLIMIT / GOGC, sync.Pool / allocation reduction, and bounded worker pools".into(),
            signals: vec![
                SignalSpec {
                    name: "go_gc_pause_ratio".into(),
                    label: "Go GC pause".into(),
                    unit: "ratio".into(),
                    promql: "sum(rate(go_gc_duration_seconds_sum{{{scope}}}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["go_gc_duration_seconds_sum".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.10,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "go_goroutines_delta".into(),
                    label: "Goroutine growth".into(),
                    unit: "count".into(),
                    promql: "sum(go_goroutines{{{scope}}}{{member_filter}})".into(),
                    required_metrics: vec!["go_goroutines".into()],
                    aggregation: SignalAggregation::Delta,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 500.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "go_goroutines_peak".into(),
                    label: "Goroutines peak".into(),
                    unit: "count".into(),
                    promql: "sum(go_goroutines{{{scope}}}{{member_filter}})".into(),
                    required_metrics: vec!["go_goroutines".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 5000.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: true,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
            ],
        },
        // 7. Node.js Runtime (`nodejs_*`)
        SignalProfile {
            schema: 1,
            kind: SignalKind::Runtime,
            engine: "nodejs".into(),
            category: "runtime".into(),
            deployment_hints: vec![],
            detect_metrics: vec![
                "nodejs_eventloop_lag_p99_seconds".into(),
                "nodejs_eventloop_lag_seconds".into(),
                "nodejs_heap_size_used_bytes".into(),
            ],
            advice: "Inspect Node.js event-loop blocking (synchronous JSON/crypto/regex work on the main thread) and V8 heap GC pressure (--max-old-space-size / memory leaks).".into(),
            typical_knobs: "Offload CPU work to Worker Threads, reduce sync JSON/serialization work, tune --max-old-space-size, and scale worker replicas".into(),
            signals: vec![
                SignalSpec {
                    name: "eventloop_lag_p99_ms".into(),
                    label: "Event-loop lag P99".into(),
                    unit: "ms".into(),
                    promql: "1000 * max(nodejs_eventloop_lag_p99_seconds{{{scope}}}{{member_filter}})".into(),
                    required_metrics: vec!["nodejs_eventloop_lag_p99_seconds".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 50.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "eventloop_lag_ms".into(),
                    label: "Event-loop lag".into(),
                    unit: "ms".into(),
                    promql: "1000 * max(nodejs_eventloop_lag_seconds{{{scope}}}{{member_filter}})".into(),
                    required_metrics: vec!["nodejs_eventloop_lag_seconds".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 50.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "v8_heap_used_ratio".into(),
                    label: "V8 heap used".into(),
                    unit: "ratio".into(),
                    promql: "sum(nodejs_heap_size_used_bytes{{{scope}}}{{member_filter}}) / (sum(nodejs_heap_size_total_bytes{{{scope}}}{{member_filter}}) > 0)".into(),
                    required_metrics: vec![
                        "nodejs_heap_size_used_bytes".into(),
                        "nodejs_heap_size_total_bytes".into(),
                    ],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.85,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
            ],
        },
        // 8. Python Runtime (`python_gc_*`, `http_requests_in_progress`, `process_open_fds`)
        SignalProfile {
            schema: 1,
            kind: SignalKind::Runtime,
            engine: "python".into(),
            category: "runtime".into(),
            deployment_hints: vec![],
            detect_metrics: vec![
                "python_gc_duration_seconds_sum".into(),
                "python_gc_collections_total".into(),
                "python_info".into(),
            ],
            advice: "Inspect Python worker concurrency (Gunicorn/Uvicorn workers, GIL contention), blocking I/O in async coroutines, GC pause overhead, and open file descriptor limits.".into(),
            typical_knobs: "Gunicorn/Uvicorn worker count & worker class, async DB/HTTP drivers (avoid blocking calls on event loop), ulimit -n, and GC thresholds".into(),
            signals: vec![
                SignalSpec {
                    name: "python_gc_pause_ratio".into(),
                    label: "Python GC pause".into(),
                    unit: "ratio".into(),
                    promql: "sum(rate(python_gc_duration_seconds_sum{{{scope}}}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["python_gc_duration_seconds_sum".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.10,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "open_fds_ratio".into(),
                    label: "Open FDs".into(),
                    unit: "ratio".into(),
                    promql: "max(process_open_fds{{{scope}}}{{member_filter}} / (process_max_fds{{{scope}}}{{member_filter}} > 0))".into(),
                    required_metrics: vec![
                        "process_open_fds".into(),
                        "process_max_fds".into(),
                    ],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.85,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
                SignalSpec {
                    name: "requests_in_progress".into(),
                    label: "In-progress requests".into(),
                    unit: "count".into(),
                    promql: "sum(http_requests_in_progress{{{scope}}}{{member_filter}})".into(),
                    required_metrics: vec!["http_requests_in_progress".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 200.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: true,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
            ],
        },
        // 9. Rust / Tokio Runtime (`tokio_*`)
        SignalProfile {
            schema: 1,
            kind: SignalKind::Runtime,
            engine: "rust-tokio".into(),
            category: "runtime".into(),
            deployment_hints: vec![],
            detect_metrics: vec![
                "tokio_worker_busy_duration_seconds_total".into(),
                "tokio_global_queue_depth".into(),
                "tokio_task_poll_duration_seconds".into(),
            ],
            advice: "Inspect Tokio worker thread saturation, blocking synchronous work inside async tasks (move to spawn_blocking), and global task queue backlog.".into(),
            typical_knobs: "TOKIO_WORKER_THREADS vs CPU limit, spawn_blocking for CPU/sync I/O, bounded channel backpressure, and lock-free contention reduction".into(),
            signals: vec![
                SignalSpec {
                    name: "tokio_worker_busy_ratio".into(),
                    label: "Tokio worker busy".into(),
                    unit: "ratio".into(),
                    promql: "avg(rate(tokio_worker_busy_duration_seconds_total{{{scope}}}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["tokio_worker_busy_duration_seconds_total".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.85,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: true,
                },
                SignalSpec {
                    name: "tokio_global_queue_depth".into(),
                    label: "Tokio global queue".into(),
                    unit: "count".into(),
                    promql: "max(tokio_global_queue_depth{{{scope}}}{{member_filter}})".into(),
                    required_metrics: vec!["tokio_global_queue_depth".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 64.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "tokio_task_poll_ms".into(),
                    label: "Task poll latency".into(),
                    unit: "ms".into(),
                    promql: "1000 * max(tokio_task_poll_duration_seconds{{{scope}}}{{member_filter}})".into(),
                    required_metrics: vec!["tokio_task_poll_duration_seconds".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 50.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
            ],
        },
        // 10. .NET Runtime (`dotnet_*`)
        SignalProfile {
            schema: 1,
            kind: SignalKind::Runtime,
            engine: "dotnet".into(),
            category: "runtime".into(),
            deployment_hints: vec![],
            detect_metrics: vec![
                "dotnet_gc_pause_time_seconds_total".into(),
                "dotnet_threadpool_queue_length".into(),
            ],
            advice: "Inspect .NET GC pause ratio (Server GC vs Workstation GC, LOH allocations) and ThreadPool starvation (sync-over-async calls).".into(),
            typical_knobs: "DOTNET_gcServer, ThreadPool MinThreads, async/await end-to-end without .Result/.Wait(), and memory limits".into(),
            signals: vec![
                SignalSpec {
                    name: "dotnet_gc_pause_ratio".into(),
                    label: ".NET GC pause".into(),
                    unit: "ratio".into(),
                    promql: "sum(rate(dotnet_gc_pause_time_seconds_total{{{scope}}}[{{rate_window}}]){{member_filter}})".into(),
                    required_metrics: vec!["dotnet_gc_pause_time_seconds_total".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 0.10,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
                SignalSpec {
                    name: "dotnet_threadpool_queue".into(),
                    label: "ThreadPool queue".into(),
                    unit: "count".into(),
                    promql: "max(dotnet_threadpool_queue_length{{{scope}}}{{member_filter}})".into(),
                    required_metrics: vec!["dotnet_threadpool_queue_length".into()],
                    aggregation: SignalAggregation::Peak,
                    threshold: Some(SignalThreshold {
                        op: ThresholdOp::Gte,
                        value: 50.0,
                        min_activity_signal: None,
                        min_activity: None,
                        require_non_negative_delta: false,
                        min_companion_signal: None,
                        min_companion_value: None,
                    }),
                    clamp01: false,
                },
            ],
        },
    ]
}

fn render_promql(template: &str, scope: &str, member_filter: &str, rate_window: &str) -> String {
    template
        .replace("{{scope}}", scope)
        .replace("{{member_filter}}", member_filter)
        .replace("{{rate_window}}", rate_window)
}

fn build_profile_scopes<'a>(
    namespace: &str,
    deployment: &str,
    scope: &str,
    member_filter: &'a str,
) -> Vec<(String, &'a str)> {
    let mut candidate_scopes: Vec<(String, &str)> = Vec::new();
    if !member_filter.is_empty() {
        candidate_scopes.push((scope.to_string(), member_filter));
    } else if !scope.trim().is_empty() && namespace.is_empty() {
        // Non-Kubernetes environments (bare-metal / VM / Docker) supply an explicit
        // label selector via `scope` (e.g. `instance=~"..."` or `job="..."`).
        candidate_scopes.push((scope.to_string(), ""));
    }
    if !deployment.is_empty() && !namespace.is_empty() {
        let ns_esc = namespace.replace('\\', "\\\\").replace('"', "\\\"");
        let dep_esc = escape_promql_regex(deployment);
        candidate_scopes.push((format!("namespace=\"{ns_esc}\",pod=~\".*{dep_esc}.*\""), ""));
        candidate_scopes.push((
            format!("namespace=\"{ns_esc}\",service=~\".*{dep_esc}.*\""),
            "",
        ));
    }
    candidate_scopes
}

/// Collect time series for all matching `SignalProfile`s of the requested `kind`.
#[allow(clippy::too_many_arguments)]
pub fn collect_profiles_of_kind<F>(
    kind: SignalKind,
    profiles: &[SignalProfile],
    safe_range: &F,
    discovered: &HashSet<String>,
    namespace: &str,
    deployment: &str,
    scope: &str,
    member_filter: &str,
    rate_window: &str,
    start: i64,
    end: i64,
    step: i64,
) -> Vec<Value>
where
    F: Fn(&str) -> Vec<Value>,
{
    let candidate_scopes = build_profile_scopes(namespace, deployment, scope, member_filter);
    if candidate_scopes.is_empty() {
        return Vec::new();
    }

    let dep_low = deployment.to_ascii_lowercase();
    let mut matching: Vec<&SignalProfile> = profiles
        .iter()
        .filter(|p| p.kind == kind)
        .filter(|p| {
            p.detect_metrics.is_empty()
                || p.detect_metrics
                    .iter()
                    .any(|m| discovered.contains(m) || discovered.iter().any(|d| d.starts_with(m)))
        })
        .collect();
    // Prefer profiles whose deployment_hints match the target name first.
    matching.sort_by_key(|p| {
        let hinted = p
            .deployment_hints
            .iter()
            .any(|h| !h.is_empty() && dep_low.contains(&h.to_ascii_lowercase()));
        if hinted {
            0usize
        } else {
            1usize
        }
    });

    let mut out = Vec::new();
    for profile in matching {
        let mut signals_out = Vec::new();
        for sig in &profile.signals {
            if !sig.required_metrics.is_empty()
                && !sig
                    .required_metrics
                    .iter()
                    .all(|req| discovered.contains(req))
            {
                continue;
            }
            let mut series_val = Value::Null;
            for (sc, mf) in &candidate_scopes {
                let expr = render_promql(&sig.promql, sc, mf, rate_window);
                let rows = safe_range(&expr);
                if !rows.is_empty() {
                    series_val = json!(round_series(
                        grid_series(start, end, step, &rows, false),
                        4,
                        sig.clamp01
                    ));
                    break;
                }
            }
            if !series_val.is_null() {
                signals_out.push(json!({
                    "name": sig.name,
                    "label": sig.label,
                    "unit": sig.unit,
                    "aggregation": sig.aggregation,
                    "threshold": sig.threshold,
                    "values": series_val,
                }));
            }
        }
        if !signals_out.is_empty() {
            out.push(json!({
                "kind": profile.kind,
                "engine": profile.engine,
                "category": profile.category,
                "advice": profile.advice,
                "typical_knobs": profile.typical_knobs,
                "signals": signals_out,
            }));
        }
    }
    out
}

fn round4(v: Option<f64>) -> Option<f64> {
    v.map(|x| (x * 10_000.0).round() / 10_000.0)
}

fn slice_load_values(
    series: Option<&Value>,
    start: i64,
    step: i64,
    load_start: i64,
    load_end: i64,
) -> Vec<f64> {
    let Some(arr) = series.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .enumerate()
        .filter_map(|(idx, val)| {
            let ts = start + (idx as i64) * step;
            if ts >= load_start && ts <= load_end {
                val.as_f64()
            } else {
                None
            }
        })
        .collect()
}

/// Summarize collected `SignalProfile` arrays (`middleware_engines`, `gateway_engines`,
/// or `runtime_profiles`) over the aligned load window and evaluate declarative thresholds.
pub fn summarize_signal_profiles(
    raw: Option<&Value>,
    start: i64,
    step: i64,
    load_start: i64,
    load_end: i64,
) -> Vec<Value> {
    let Some(arr) = raw.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for prof in arr {
        let Some(pobj) = prof.as_object() else {
            continue;
        };
        let Some(sigs) = pobj.get("signals").and_then(|v| v.as_array()) else {
            continue;
        };
        // First pass: compute peak/min/delta/effective value for every signal in this profile.
        let mut computed: Vec<(Map<String, Value>, Option<SignalThreshold>)> = Vec::new();
        let mut peaks_by_name: HashMap<String, f64> = HashMap::new();
        for s in sigs {
            let Some(sobj) = s.as_object() else {
                continue;
            };
            let name = sobj
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("signal")
                .to_string();
            let label = sobj
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or(&name)
                .to_string();
            let unit = sobj
                .get("unit")
                .and_then(|v| v.as_str())
                .unwrap_or("count")
                .to_string();
            let agg: SignalAggregation = sobj
                .get("aggregation")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or(SignalAggregation::Peak);
            let threshold: Option<SignalThreshold> = sobj
                .get("threshold")
                .filter(|v| v.is_object())
                .and_then(|v| serde_json::from_value(v.clone()).ok());

            let vals = slice_load_values(sobj.get("values"), start, step, load_start, load_end);
            let peak = round4(vals.iter().copied().reduce(f64::max));
            let min = round4(vals.iter().copied().reduce(f64::min));
            let delta = if vals.len() >= 2 {
                round4(Some(vals[vals.len() - 1] - vals[0]))
            } else if vals.len() == 1 {
                Some(0.0)
            } else {
                None
            };
            let value = match agg {
                SignalAggregation::Peak => peak,
                SignalAggregation::Min => min,
                SignalAggregation::Delta => delta,
            };
            if let Some(p) = peak {
                peaks_by_name.insert(name.clone(), p);
            }
            let mut m = Map::new();
            m.insert("name".into(), json!(name));
            m.insert("label".into(), json!(label));
            m.insert("unit".into(), json!(unit));
            m.insert("aggregation".into(), json!(agg.as_str()));
            m.insert("value".into(), json!(value));
            m.insert("peak".into(), json!(peak));
            m.insert("min".into(), json!(min));
            m.insert("delta".into(), json!(delta));
            computed.push((m, threshold));
        }

        // Second pass: evaluate threshold breaches with activity/delta/companion guards.
        let mut sig_summaries = Vec::new();
        let mut breached_signals = Vec::new();
        for (mut m, th_opt) in computed {
            let mut breached = false;
            if let (Some(val), Some(th)) =
                (m.get("value").and_then(|v| v.as_f64()), th_opt.as_ref())
            {
                let raw_hit = match th.op {
                    ThresholdOp::Gte => val >= th.value,
                    ThresholdOp::Lte => val <= th.value,
                };
                let activity_ok = match (&th.min_activity_signal, th.min_activity) {
                    (Some(sig_name), Some(min_act)) => {
                        peaks_by_name.get(sig_name).copied().unwrap_or(min_act) >= min_act
                    }
                    _ => true,
                };
                let delta_ok = !th.require_non_negative_delta
                    || m.get("delta")
                        .and_then(|v| v.as_f64())
                        .map_or(true, |d| d >= 0.0);
                let companion_ok = match (&th.min_companion_signal, th.min_companion_value) {
                    (Some(sig_name), Some(min_v)) => {
                        peaks_by_name.get(sig_name).copied().unwrap_or(min_v) >= min_v
                    }
                    _ => true,
                };
                breached = raw_hit && activity_ok && delta_ok && companion_ok;
            }
            m.insert("breached".into(), json!(breached));
            if breached {
                if let Some(n) = m.get("name").and_then(|v| v.as_str()) {
                    breached_signals.push(n.to_string());
                }
            }
            sig_summaries.push(Value::Object(m));
        }

        out.push(json!({
            "kind": pobj.get("kind").cloned().unwrap_or(json!("middleware")),
            "engine": pobj.get("engine").cloned().unwrap_or(json!("custom")),
            "category": pobj.get("category").cloned().unwrap_or(json!("middleware")),
            "advice": pobj.get("advice").cloned().unwrap_or(json!("")),
            "typical_knobs": pobj.get("typical_knobs").cloned().unwrap_or(json!("")),
            "degraded": !breached_signals.is_empty(),
            "breached_signals": breached_signals,
            "signals": sig_summaries,
        }));
    }
    out
}

/// Format a summarized signal value concisely with its unit (ASCII only).
pub fn format_signal_value(sig: &Value) -> String {
    let Some(v) = sig.get("value").and_then(|v| v.as_f64()) else {
        return "N/A".into();
    };
    let unit = sig.get("unit").and_then(|v| v.as_str()).unwrap_or("count");
    match unit {
        "ratio" => format!("{:.1}%", v * 100.0),
        "ms" => format!("{v:.1}ms"),
        "/s" => format!("{v:.1}/s"),
        "count" if (v - v.round()).abs() < 1e-9 => format!("{}", v.round() as i64),
        "count" => format!("{v:.1}"),
        other => format!("{v:.1}{other}"),
    }
}

/// Extract breached declarative middleware profiles from non-mock dependency items.
pub fn detect_middleware_profile_issues(deps_items: &[Value]) -> Vec<Value> {
    let mut issues = Vec::new();
    for dep in deps_items {
        if dep["mode"].as_str() == Some("mock") {
            continue;
        }
        let Some(profs) = dep
            .pointer("/metrics/middleware_engines")
            .and_then(|v| v.as_array())
        else {
            continue;
        };
        for prof in profs {
            if prof["degraded"].as_bool() != Some(true) {
                continue;
            }
            let mut item = prof.clone();
            if let Some(obj) = item.as_object_mut() {
                obj.insert("name".into(), dep["name"].clone());
            }
            issues.push(item);
        }
    }
    issues
}

/// Extract breached declarative gateway profiles from the target service or non-mock deps.
pub fn detect_gateway_profile_issues(
    service_diag: Option<&Value>,
    deps_items: &[Value],
) -> Vec<Value> {
    let mut issues = Vec::new();
    if let Some(profs) = service_diag
        .and_then(|d| d.get("gateway_engines"))
        .and_then(|v| v.as_array())
    {
        for prof in profs {
            if prof["degraded"].as_bool() != Some(true) {
                continue;
            }
            let mut item = prof.clone();
            if let Some(obj) = item.as_object_mut() {
                obj.insert("name".into(), json!("ingress"));
            }
            issues.push(item);
        }
    }
    for dep in deps_items {
        if dep["mode"].as_str() == Some("mock") {
            continue;
        }
        let Some(profs) = dep
            .pointer("/metrics/gateway_engines")
            .and_then(|v| v.as_array())
        else {
            continue;
        };
        for prof in profs {
            if prof["degraded"].as_bool() != Some(true) {
                continue;
            }
            let mut item = prof.clone();
            if let Some(obj) = item.as_object_mut() {
                obj.insert("name".into(), dep["name"].clone());
            }
            issues.push(item);
        }
    }
    issues
}

/// Extract breached declarative runtime profiles from target service diagnostics.
pub fn detect_runtime_profile_issues(service_diag: Option<&Value>) -> Vec<Value> {
    let mut issues = Vec::new();
    if let Some(profs) = service_diag
        .and_then(|d| d.get("runtime_profiles"))
        .and_then(|v| v.as_array())
    {
        for prof in profs {
            if prof["degraded"].as_bool() != Some(true) {
                continue;
            }
            let mut item = prof.clone();
            if let Some(obj) = item.as_object_mut() {
                obj.insert("name".into(), json!("service"));
            }
            issues.push(item);
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prom_row(ts: i64, v1: &str, v2: &str) -> Vec<Value> {
        vec![json!({"metric": {}, "values": [[ts, v1], [ts + 15, v2]]})]
    }

    #[test]
    fn builtin_signal_profiles_all_pass_strict_validation() {
        let builtins = builtin_signal_profiles();
        assert!(builtins.len() >= 5);
        for p in &builtins {
            validate_signal_profile(p).unwrap_or_else(|e| {
                panic!("built-in profile '{}' failed validation: {e}", p.engine)
            });
        }
    }

    #[test]
    fn validate_signal_profile_rejects_unscoped_or_secret_promql() {
        let mut p = builtin_signal_profiles().into_iter().next().unwrap();
        p.signals[0].promql = "sum(my_custom_metric)".into();
        let err = validate_signal_profile(&p).unwrap_err().to_string();
        assert!(err.contains("{{scope}}"), "unexpected error: {err}");

        p.signals[0].promql = "sum(my_secret_token{{{scope}}})".into();
        let err = validate_signal_profile(&p).unwrap_err().to_string();
        assert!(err.contains("secret") || err.contains("token"), "{err}");
    }

    #[test]
    fn collect_and_summarize_supports_non_k8s_scope_and_elasticsearch_memcached_envoy() {
        let builtins = builtin_signal_profiles();
        let discovered: HashSet<String> = [
            "elasticsearch_thread_pool_rejected_count",
            "elasticsearch_jvm_memory_used_bytes",
            "elasticsearch_jvm_memory_max_bytes",
            "memcached_commands_total",
            "memcached_items_evicted_total",
            "envoy_cluster_upstream_rq_pending_overflow",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        // Non-K8s bare-metal / VM scope (namespace is empty, scope uses instance label!)
        let bare_metal_range = |expr: &str| -> Vec<Value> {
            assert!(
                expr.contains("instance=\"es-node-1:9114\""),
                "expected non-K8s instance scope in expr: {expr}"
            );
            if expr.contains("elasticsearch_thread_pool_rejected_count") {
                prom_row(1000, "0.0", "5.5")
            } else if expr.contains("elasticsearch_jvm_memory_used_bytes") {
                prom_row(1000, "0.82", "0.91")
            } else {
                Vec::new()
            }
        };

        let collected = collect_profiles_of_kind(
            SignalKind::Middleware,
            &builtins,
            &bare_metal_range,
            &discovered,
            "",
            "",
            "instance=\"es-node-1:9114\"",
            "",
            "1m",
            1000,
            1015,
            15,
        );
        assert_eq!(collected.len(), 1);
        assert_eq!(collected[0]["engine"], "elasticsearch");

        let summarized = summarize_signal_profiles(Some(&json!(collected)), 1000, 15, 1000, 1015);
        assert_eq!(summarized.len(), 1);
        assert_eq!(summarized[0]["degraded"], true);
        let breached = summarized[0]["breached_signals"].as_array().unwrap();
        assert!(breached.iter().any(|v| v == "thread_pool_rejected_per_sec"));
        assert!(breached.iter().any(|v| v == "jvm_heap_used_ratio"));

        // Memcached low hit ratio while idle (ops < 10/s) must NOT breach.
        let idle_mc = json!([{
            "kind": "middleware",
            "engine": "memcached",
            "category": "cache",
            "advice": "",
            "typical_knobs": "",
            "signals": [
                {
                    "name": "hit_ratio",
                    "label": "Hit ratio",
                    "unit": "ratio",
                    "aggregation": "min",
                    "threshold": {
                        "op": "lte",
                        "value": 0.80,
                        "min_activity_signal": "ops_per_sec",
                        "min_activity": 10.0
                    },
                    "values": [0.40, 0.45]
                },
                {
                    "name": "ops_per_sec",
                    "label": "Commands",
                    "unit": "/s",
                    "aggregation": "peak",
                    "threshold": null,
                    "values": [2.0, 3.0]
                }
            ]
        }]);
        let idle_sum = summarize_signal_profiles(Some(&idle_mc), 1000, 15, 1000, 1015);
        assert_eq!(idle_sum[0]["degraded"], false);
    }

    #[test]
    fn healthy_nginx_ingress_emits_baseline_signals_without_errors() {
        let profiles = builtin_signal_profiles();
        let discovered: HashSet<String> = [
            "nginx_ingress_controller_requests".to_string(),
            "nginx_ingress_controller_nginx_process_connections".to_string(),
        ]
        .into_iter()
        .collect();
        let safe_range = |expr: &str| -> Vec<Value> {
            if expr.contains("status=~\"5..\"") || expr.contains("status=\"429\"") {
                Vec::new()
            } else if expr.contains("nginx_ingress_controller_requests") {
                vec![json!({"values": [[1000, "125.5"], [1010, "130.0"]]})]
            } else if expr.contains("nginx_ingress_controller_nginx_process_connections") {
                vec![json!({"values": [[1000, "18"], [1010, "20"]]})]
            } else {
                Vec::new()
            }
        };
        let gw = collect_profiles_of_kind(
            SignalKind::Gateway,
            &profiles,
            &safe_range,
            &discovered,
            "default",
            "ingress-nginx-controller",
            "namespace=\"default\"",
            "",
            "2m",
            1000,
            1010,
            10,
        );
        assert_eq!(gw.len(), 1);
        assert_eq!(gw[0]["engine"], "nginx-ingress");
        let names: Vec<&str> = gw[0]["signals"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s["name"].as_str())
            .collect();
        assert!(names.contains(&"requests_per_sec"));
        assert!(names.contains(&"active_connections"));
    }
}
