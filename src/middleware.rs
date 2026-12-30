use serde_json::{json, Map, Value};
use std::collections::HashSet;

use crate::prometheus::{escape_promql_regex, grid_series, round_series};

/// Build candidate PromQL label scopes for a dependency Deployment without ever
/// falling back to an unscoped namespace query (which would falsely attach a
/// sibling Redis/MQ Pod's exporter metrics to an unrelated application workload).
fn build_candidate_scopes<'a>(
    namespace: &str,
    deployment: &str,
    scope: &str,
    member_filter: &'a str,
) -> Vec<(String, &'a str)> {
    let ns_esc = namespace.replace('\\', "\\\\").replace('"', "\\\"");
    let dep_esc = escape_promql_regex(deployment);
    let mut candidate_scopes: Vec<(String, &str)> = Vec::new();
    if !member_filter.is_empty() {
        candidate_scopes.push((scope.to_string(), member_filter));
    }
    if !deployment.is_empty() {
        candidate_scopes.push((format!("namespace=\"{ns_esc}\",pod=~\".*{dep_esc}.*\""), ""));
        candidate_scopes.push((
            format!("namespace=\"{ns_esc}\",service=~\".*{dep_esc}.*\""),
            "",
        ));
    }
    candidate_scopes
}

fn query_scoped_series<F>(
    safe_range: &F,
    candidate_scopes: &[(String, &str)],
    start: i64,
    end: i64,
    step: i64,
    expr_fn: &dyn Fn(&str, &str) -> String,
    clamp01: bool,
) -> Value
where
    F: Fn(&str) -> Vec<Value>,
{
    for (sc, mf) in candidate_scopes {
        let expr = expr_fn(sc, mf);
        if expr.is_empty() {
            continue;
        }
        let rows = safe_range(&expr);
        if !rows.is_empty() {
            return json!(round_series(
                grid_series(start, end, step, &rows, false),
                4,
                clamp01
            ));
        }
    }
    Value::Null
}

/// Auto-detect and normalize cache engine diagnostics from standard Prometheus
/// exporters (`redis_exporter` for Redis/Valkey). Matches sidecar or standalone
/// exporters scoped to the target Deployment without requiring cache credentials.
#[allow(clippy::too_many_arguments)]
pub fn collect_cache_engine_diagnostics<F>(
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
) -> Value
where
    F: Fn(&str) -> Vec<Value>,
{
    let has_redis = discovered.iter().any(|m| {
        m.starts_with("redis_keyspace_")
            || m.starts_with("redis_memory_")
            || m == "redis_evicted_keys_total"
            || m == "redis_blocked_clients"
            || m == "redis_connected_clients"
            || m == "redis_up"
    });
    if !has_redis {
        return Value::Null;
    }

    let candidate_scopes = build_candidate_scopes(namespace, deployment, scope, member_filter);
    if candidate_scopes.is_empty() {
        return Value::Null;
    }

    let q = |expr_fn: &dyn Fn(&str, &str) -> String, clamp01: bool| -> Value {
        query_scoped_series(
            safe_range,
            &candidate_scopes,
            start,
            end,
            step,
            expr_fn,
            clamp01,
        )
    };

    let hit_ratio = if discovered.contains("redis_keyspace_hits_total")
        && discovered.contains("redis_keyspace_misses_total")
    {
        q(
            &|sc, mf| {
                format!(
                    "sum(rate(redis_keyspace_hits_total{{{sc}}}[{rate_window}]){mf}) / ((sum(rate(redis_keyspace_hits_total{{{sc}}}[{rate_window}]){mf}) + sum(rate(redis_keyspace_misses_total{{{sc}}}[{rate_window}]){mf})) > 0)"
                )
            },
            true,
        )
    } else {
        Value::Null
    };

    let evicted_keys_per_sec = if discovered.contains("redis_evicted_keys_total") {
        q(
            &|sc, mf| format!("sum(rate(redis_evicted_keys_total{{{sc}}}[{rate_window}]){mf})"),
            false,
        )
    } else {
        Value::Null
    };

    let memory_used_ratio = if discovered.contains("redis_memory_used_bytes")
        && discovered.contains("redis_memory_max_bytes")
    {
        q(
            &|sc, mf| {
                format!(
                    "sum(redis_memory_used_bytes{{{sc}}}{mf}) / (sum(redis_memory_max_bytes{{{sc}}}{mf}) > 0)"
                )
            },
            true,
        )
    } else {
        Value::Null
    };

    let mem_fragmentation_ratio = if discovered.contains("redis_mem_fragmentation_ratio") {
        q(
            &|sc, mf| format!("max(redis_mem_fragmentation_ratio{{{sc}}}{mf})"),
            false,
        )
    } else {
        Value::Null
    };

    let blocked_clients = if discovered.contains("redis_blocked_clients") {
        q(
            &|sc, mf| format!("sum(redis_blocked_clients{{{sc}}}{mf})"),
            false,
        )
    } else {
        Value::Null
    };

    let connected_clients_ratio = if discovered.contains("redis_connected_clients")
        && discovered.contains("redis_config_maxclients")
    {
        q(
            &|sc, mf| {
                format!(
                    "sum(redis_connected_clients{{{sc}}}{mf}) / (sum(redis_config_maxclients{{{sc}}}{mf}) > 0)"
                )
            },
            true,
        )
    } else {
        Value::Null
    };

    let slowlog_len = if discovered.contains("redis_slowlog_length") {
        q(
            &|sc, mf| format!("max(redis_slowlog_length{{{sc}}}{mf})"),
            false,
        )
    } else {
        Value::Null
    };

    let ops_per_sec = if discovered.contains("redis_commands_processed_total") {
        q(
            &|sc, mf| {
                format!("sum(rate(redis_commands_processed_total{{{sc}}}[{rate_window}]){mf})")
            },
            false,
        )
    } else {
        Value::Null
    };

    let any_present = [
        &hit_ratio,
        &evicted_keys_per_sec,
        &memory_used_ratio,
        &mem_fragmentation_ratio,
        &blocked_clients,
        &connected_clients_ratio,
        &slowlog_len,
        &ops_per_sec,
    ]
    .iter()
    .any(|v| !v.is_null());

    if !any_present {
        return Value::Null;
    }

    json!({
        "engine": "redis",
        "hit_ratio": hit_ratio,
        "evicted_keys_per_sec": evicted_keys_per_sec,
        "memory_used_ratio": memory_used_ratio,
        "mem_fragmentation_ratio": mem_fragmentation_ratio,
        "blocked_clients": blocked_clients,
        "connected_clients_ratio": connected_clients_ratio,
        "slowlog_len": slowlog_len,
        "ops_per_sec": ops_per_sec,
    })
}

/// Auto-detect and normalize message queue diagnostics from standard Prometheus
/// exporters (`kafka_exporter`, `rabbitmq_exporter` / `rabbitmq_prometheus`,
/// and `rocketmq_exporter`) without requiring broker credentials.
#[allow(clippy::too_many_arguments)]
pub fn collect_mq_engine_diagnostics<F>(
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
) -> Value
where
    F: Fn(&str) -> Vec<Value>,
{
    let has_kafka = discovered.iter().any(|m| {
        m.starts_with("kafka_consumergroup_")
            || m.starts_with("kafka_topic_partition_")
            || m == "kafka_brokers"
    });
    let has_rabbitmq = discovered
        .iter()
        .any(|m| m.starts_with("rabbitmq_queue_messages") || m == "rabbitmq_connections");
    let has_rocketmq = discovered.iter().any(|m| {
        m.starts_with("rocketmq_group_")
            || m.starts_with("rocketmq_consumer_")
            || m == "rocketmq_send_back_nums"
    });
    if !has_kafka && !has_rabbitmq && !has_rocketmq {
        return Value::Null;
    }

    let candidate_scopes = build_candidate_scopes(namespace, deployment, scope, member_filter);
    if candidate_scopes.is_empty() {
        return Value::Null;
    }

    let q = |expr_fn: &dyn Fn(&str, &str) -> String, clamp01: bool| -> Value {
        query_scoped_series(
            safe_range,
            &candidate_scopes,
            start,
            end,
            step,
            expr_fn,
            clamp01,
        )
    };

    let dep_low = deployment.to_ascii_lowercase();
    let mut engines_to_try: Vec<&str> = Vec::new();
    let push_if = |v: &mut Vec<&str>, eng: &'static str, present: bool| {
        if present && !v.contains(&eng) {
            v.push(eng);
        }
    };
    if dep_low.contains("rabbit") || dep_low.contains("rmq") && !dep_low.contains("rocket") {
        push_if(&mut engines_to_try, "rabbitmq", has_rabbitmq);
    } else if dep_low.contains("rocket") {
        push_if(&mut engines_to_try, "rocketmq", has_rocketmq);
    } else if dep_low.contains("kafka") {
        push_if(&mut engines_to_try, "kafka", has_kafka);
    }
    push_if(&mut engines_to_try, "kafka", has_kafka);
    push_if(&mut engines_to_try, "rabbitmq", has_rabbitmq);
    push_if(&mut engines_to_try, "rocketmq", has_rocketmq);

    for engine in engines_to_try {
        let (consumer_lag, partition_skew_ratio, unacked_messages, broker_issues, message_rate) =
            match engine {
                "kafka" => {
                    let lag_metric = if discovered.contains("kafka_consumergroup_lag") {
                        Some("kafka_consumergroup_lag")
                    } else if discovered.contains("kafka_consumergroup_lag_sum") {
                        Some("kafka_consumergroup_lag_sum")
                    } else {
                        None
                    };
                    let lag = match lag_metric {
                        Some(m) => q(&|sc, mf| format!("sum({m}{{{sc}}}{mf})"), false),
                        None => Value::Null,
                    };
                    let skew = if discovered.contains("kafka_consumergroup_lag") {
                        q(
                            &|sc, mf| {
                                format!(
                                    "max(kafka_consumergroup_lag{{{sc}}}{mf}) / (avg(kafka_consumergroup_lag{{{sc}}}{mf}) > 0)"
                                )
                            },
                            false,
                        )
                    } else {
                        Value::Null
                    };
                    let issues = if discovered
                        .contains("kafka_topic_partition_under_replicated_partition")
                    {
                        q(
                            &|sc, mf| {
                                format!(
                                        "sum(kafka_topic_partition_under_replicated_partition{{{sc}}}{mf})"
                                    )
                            },
                            false,
                        )
                    } else {
                        Value::Null
                    };
                    let rate = if discovered.contains("kafka_topic_partition_current_offset") {
                        q(
                            &|sc, mf| {
                                format!(
                                    "sum(rate(kafka_topic_partition_current_offset{{{sc}}}[{rate_window}]){mf})"
                                )
                            },
                            false,
                        )
                    } else {
                        Value::Null
                    };
                    (lag, skew, Value::Null, issues, rate)
                }
                "rabbitmq" => {
                    let ready_metric = if discovered.contains("rabbitmq_queue_messages_ready") {
                        Some("rabbitmq_queue_messages_ready")
                    } else if discovered.contains("rabbitmq_queue_messages") {
                        Some("rabbitmq_queue_messages")
                    } else {
                        None
                    };
                    let lag = match ready_metric {
                        Some(m) => q(&|sc, mf| format!("sum({m}{{{sc}}}{mf})"), false),
                        None => Value::Null,
                    };
                    let skew = match ready_metric {
                        Some(m) => q(
                            &|sc, mf| format!("max({m}{{{sc}}}{mf}) / (avg({m}{{{sc}}}{mf}) > 0)"),
                            false,
                        ),
                        None => Value::Null,
                    };
                    let unacked = if discovered.contains("rabbitmq_queue_messages_unacked") {
                        q(
                            &|sc, mf| format!("sum(rabbitmq_queue_messages_unacked{{{sc}}}{mf})"),
                            false,
                        )
                    } else {
                        Value::Null
                    };
                    let rate = if discovered.contains("rabbitmq_queue_messages_published_total") {
                        q(
                            &|sc, mf| {
                                format!(
                                    "sum(rate(rabbitmq_queue_messages_published_total{{{sc}}}[{rate_window}]){mf})"
                                )
                            },
                            false,
                        )
                    } else {
                        Value::Null
                    };
                    (lag, skew, unacked, Value::Null, rate)
                }
                "rocketmq" => {
                    let diff_metric = if discovered.contains("rocketmq_group_diff") {
                        Some("rocketmq_group_diff")
                    } else if discovered.contains("rocketmq_consumer_lag") {
                        Some("rocketmq_consumer_lag")
                    } else {
                        None
                    };
                    let lag = match diff_metric {
                        Some(m) => q(&|sc, mf| format!("sum({m}{{{sc}}}{mf})"), false),
                        None => Value::Null,
                    };
                    let skew = match diff_metric {
                        Some(m) => q(
                            &|sc, mf| format!("max({m}{{{sc}}}{mf}) / (avg({m}{{{sc}}}{mf}) > 0)"),
                            false,
                        ),
                        None => Value::Null,
                    };
                    let issues = if discovered.contains("rocketmq_send_back_nums") {
                        q(
                            &|sc, mf| {
                                format!(
                                    "sum(rate(rocketmq_send_back_nums{{{sc}}}[{rate_window}]){mf})"
                                )
                            },
                            false,
                        )
                    } else {
                        Value::Null
                    };
                    let rate = if discovered.contains("rocketmq_group_get_nums") {
                        q(
                            &|sc, mf| {
                                format!(
                                    "sum(rate(rocketmq_group_get_nums{{{sc}}}[{rate_window}]){mf})"
                                )
                            },
                            false,
                        )
                    } else {
                        Value::Null
                    };
                    (lag, skew, Value::Null, issues, rate)
                }
                _ => continue,
            };

        let any_present = [
            &consumer_lag,
            &partition_skew_ratio,
            &unacked_messages,
            &broker_issues,
            &message_rate,
        ]
        .iter()
        .any(|v| !v.is_null());

        if any_present {
            return json!({
                "engine": engine,
                "consumer_lag": consumer_lag,
                "partition_skew_ratio": partition_skew_ratio,
                "unacked_messages": unacked_messages,
                "broker_issues": broker_issues,
                "message_rate": message_rate,
            });
        }
    }

    Value::Null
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

fn peak_in_window(
    series: Option<&Value>,
    start: i64,
    step: i64,
    load_start: i64,
    load_end: i64,
) -> Option<f64> {
    let vals = slice_load_values(series, start, step, load_start, load_end);
    round4(vals.into_iter().reduce(f64::max))
}

fn min_in_window(
    series: Option<&Value>,
    start: i64,
    step: i64,
    load_start: i64,
    load_end: i64,
) -> Option<f64> {
    let vals = slice_load_values(series, start, step, load_start, load_end);
    round4(vals.into_iter().reduce(f64::min))
}

fn delta_in_window(
    series: Option<&Value>,
    start: i64,
    step: i64,
    load_start: i64,
    load_end: i64,
) -> Option<f64> {
    let vals = slice_load_values(series, start, step, load_start, load_end);
    if vals.len() >= 2 {
        round4(Some(vals[vals.len() - 1] - vals[0]))
    } else if vals.len() == 1 {
        Some(0.0)
    } else {
        None
    }
}

/// Summarize `diagnostics.cache_engine` series over the load window.
pub fn summarize_cache_engine(
    raw: Option<&Value>,
    start: i64,
    step: i64,
    load_start: i64,
    load_end: i64,
) -> Value {
    let Some(ce) = raw.and_then(|v| v.as_object()) else {
        return Value::Null;
    };
    json!({
        "engine": ce.get("engine").cloned().unwrap_or(Value::Null),
        "hit_ratio_min": min_in_window(ce.get("hit_ratio"), start, step, load_start, load_end),
        "evicted_keys_per_sec_peak": peak_in_window(ce.get("evicted_keys_per_sec"), start, step, load_start, load_end),
        "memory_used_ratio_peak": peak_in_window(ce.get("memory_used_ratio"), start, step, load_start, load_end),
        "mem_fragmentation_ratio_peak": peak_in_window(ce.get("mem_fragmentation_ratio"), start, step, load_start, load_end),
        "blocked_clients_peak": peak_in_window(ce.get("blocked_clients"), start, step, load_start, load_end),
        "connected_clients_ratio_peak": peak_in_window(ce.get("connected_clients_ratio"), start, step, load_start, load_end),
        "slowlog_len_peak": peak_in_window(ce.get("slowlog_len"), start, step, load_start, load_end),
        "ops_per_sec_peak": peak_in_window(ce.get("ops_per_sec"), start, step, load_start, load_end),
    })
}

/// Summarize `diagnostics.mq_engine` series over the load window.
pub fn summarize_mq_engine(
    raw: Option<&Value>,
    start: i64,
    step: i64,
    load_start: i64,
    load_end: i64,
) -> Value {
    let Some(mq) = raw.and_then(|v| v.as_object()) else {
        return Value::Null;
    };
    json!({
        "engine": mq.get("engine").cloned().unwrap_or(Value::Null),
        "consumer_lag_peak": peak_in_window(mq.get("consumer_lag"), start, step, load_start, load_end),
        "consumer_lag_delta": delta_in_window(mq.get("consumer_lag"), start, step, load_start, load_end),
        "partition_skew_ratio_peak": peak_in_window(mq.get("partition_skew_ratio"), start, step, load_start, load_end),
        "unacked_messages_peak": peak_in_window(mq.get("unacked_messages"), start, step, load_start, load_end),
        "broker_issues_peak": peak_in_window(mq.get("broker_issues"), start, step, load_start, load_end),
        "message_rate_peak": peak_in_window(mq.get("message_rate"), start, step, load_start, load_end),
    })
}

/// Evaluate cache engine summary symptoms (single source of truth for diagnosis & HTML report).
pub fn cache_engine_symptoms(ce: &Map<String, Value>) -> Vec<&'static str> {
    let hit_min = ce.get("hit_ratio_min").and_then(|v| v.as_f64());
    let evict = ce.get("evicted_keys_per_sec_peak").and_then(|v| v.as_f64());
    let mem_r = ce.get("memory_used_ratio_peak").and_then(|v| v.as_f64());
    let frag = ce
        .get("mem_fragmentation_ratio_peak")
        .and_then(|v| v.as_f64());
    let blocked = ce.get("blocked_clients_peak").and_then(|v| v.as_f64());
    let conn_r = ce
        .get("connected_clients_ratio_peak")
        .and_then(|v| v.as_f64());
    let ops = ce.get("ops_per_sec_peak").and_then(|v| v.as_f64());

    let mut symptoms: Vec<&'static str> = Vec::new();
    if evict.is_some_and(|v| v >= 1.0) {
        symptoms.push("evictions");
    }
    if mem_r.is_some_and(|v| v >= 0.85) {
        symptoms.push("memory_sat");
    }
    if hit_min.is_some_and(|v| v < 0.80) && ops.unwrap_or(10.0) >= 10.0 {
        symptoms.push("low_hit_ratio");
    }
    if frag.is_some_and(|v| v >= 2.0) && mem_r.unwrap_or(0.5) >= 0.50 {
        symptoms.push("mem_fragmentation");
    }
    if blocked.is_some_and(|v| v >= 1.0) {
        symptoms.push("blocked_clients");
    }
    if conn_r.is_some_and(|v| v >= 0.85) {
        symptoms.push("conn_sat");
    }
    symptoms
}

/// Evaluate MQ engine summary symptoms (single source of truth for diagnosis & HTML report).
pub fn mq_engine_symptoms(mq: &Map<String, Value>) -> Vec<&'static str> {
    let lag_peak = mq.get("consumer_lag_peak").and_then(|v| v.as_f64());
    let lag_delta = mq.get("consumer_lag_delta").and_then(|v| v.as_f64());
    let skew = mq.get("partition_skew_ratio_peak").and_then(|v| v.as_f64());
    let unacked = mq.get("unacked_messages_peak").and_then(|v| v.as_f64());
    let issues = mq.get("broker_issues_peak").and_then(|v| v.as_f64());

    let mut symptoms: Vec<&'static str> = Vec::new();
    if lag_delta.is_some_and(|v| v >= 100.0) {
        symptoms.push("lag_growth");
    }
    if lag_peak.is_some_and(|v| v >= 1000.0) && lag_delta.unwrap_or(0.0) >= 0.0 {
        symptoms.push("high_backlog");
    }
    if skew.is_some_and(|v| v >= 3.0) && lag_peak.unwrap_or(0.0) >= 100.0 {
        symptoms.push("partition_skew");
    }
    if unacked.is_some_and(|v| v >= 500.0) || issues.is_some_and(|v| v >= 1.0) {
        symptoms.push("broker_or_unacked");
    }
    symptoms
}

/// Collect `CACHE_ENGINE_BOTTLENECK` issue records from non-mock dependency items.
pub fn detect_cache_engine_issues(deps_items: &[Value]) -> Vec<Value> {
    let mut issues = Vec::new();
    for dep in deps_items {
        if dep["mode"].as_str() == Some("mock") {
            continue;
        }
        let Some(ce) = dep
            .pointer("/metrics/cache_engine")
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        let symptoms = cache_engine_symptoms(ce);
        if symptoms.is_empty() {
            continue;
        }
        issues.push(json!({
            "name": dep["name"],
            "engine": ce.get("engine").and_then(|v| v.as_str()).unwrap_or("cache"),
            "symptoms": symptoms,
            "hit_ratio_min": ce.get("hit_ratio_min").cloned().unwrap_or(Value::Null),
            "evicted_keys_per_sec_peak": ce.get("evicted_keys_per_sec_peak").cloned().unwrap_or(Value::Null),
            "memory_used_ratio_peak": ce.get("memory_used_ratio_peak").cloned().unwrap_or(Value::Null),
            "mem_fragmentation_ratio_peak": ce.get("mem_fragmentation_ratio_peak").cloned().unwrap_or(Value::Null),
            "blocked_clients_peak": ce.get("blocked_clients_peak").cloned().unwrap_or(Value::Null),
            "connected_clients_ratio_peak": ce.get("connected_clients_ratio_peak").cloned().unwrap_or(Value::Null),
            "slowlog_len_peak": ce.get("slowlog_len_peak").cloned().unwrap_or(Value::Null),
            "ops_per_sec_peak": ce.get("ops_per_sec_peak").cloned().unwrap_or(Value::Null),
        }));
    }
    issues
}

/// Collect `MQ_ENGINE_BOTTLENECK` issue records from non-mock dependency items.
pub fn detect_mq_engine_issues(deps_items: &[Value]) -> Vec<Value> {
    let mut issues = Vec::new();
    for dep in deps_items {
        if dep["mode"].as_str() == Some("mock") {
            continue;
        }
        let Some(mq) = dep
            .pointer("/metrics/mq_engine")
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        let symptoms = mq_engine_symptoms(mq);
        if symptoms.is_empty() {
            continue;
        }
        issues.push(json!({
            "name": dep["name"],
            "engine": mq.get("engine").and_then(|v| v.as_str()).unwrap_or("mq"),
            "symptoms": symptoms,
            "consumer_lag_peak": mq.get("consumer_lag_peak").cloned().unwrap_or(Value::Null),
            "consumer_lag_delta": mq.get("consumer_lag_delta").cloned().unwrap_or(Value::Null),
            "partition_skew_ratio_peak": mq.get("partition_skew_ratio_peak").cloned().unwrap_or(Value::Null),
            "unacked_messages_peak": mq.get("unacked_messages_peak").cloned().unwrap_or(Value::Null),
            "broker_issues_peak": mq.get("broker_issues_peak").cloned().unwrap_or(Value::Null),
            "message_rate_peak": mq.get("message_rate_peak").cloned().unwrap_or(Value::Null),
        }));
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prom_row(ts: i64, val: &str) -> Vec<Value> {
        vec![json!({"metric": {}, "values": [[ts, val], [ts + 15, val]]})]
    }

    #[test]
    fn collect_cache_engine_scopes_to_redis_deployment_and_ignores_unrelated_workload() {
        let discovered: HashSet<String> = [
            "redis_keyspace_hits_total",
            "redis_keyspace_misses_total",
            "redis_evicted_keys_total",
            "redis_memory_used_bytes",
            "redis_memory_max_bytes",
            "redis_mem_fragmentation_ratio",
            "redis_blocked_clients",
            "redis_commands_processed_total",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let expected_dep = escape_promql_regex("redis-cache");
        let fake_range = |expr: &str| -> Vec<Value> {
            if !expr.contains(&expected_dep) {
                return Vec::new();
            }
            if expr.contains("redis_keyspace_hits_total") {
                prom_row(1000, "0.62")
            } else if expr.contains("redis_evicted_keys_total") {
                prom_row(1000, "18.5")
            } else if expr.contains("redis_memory_used_bytes") {
                prom_row(1000, "0.91")
            } else if expr.contains("redis_mem_fragmentation_ratio") {
                prom_row(1000, "1.35")
            } else if expr.contains("redis_blocked_clients") {
                prom_row(1000, "3")
            } else if expr.contains("redis_commands_processed_total") {
                prom_row(1000, "420")
            } else {
                Vec::new()
            }
        };

        let out = collect_cache_engine_diagnostics(
            &fake_range,
            &discovered,
            "loadtest",
            "redis-cache",
            "namespace=\"loadtest\"",
            "",
            "1m",
            1000,
            1015,
            15,
        );
        assert_eq!(out["engine"], "redis");
        assert_eq!(out["hit_ratio"], json!([0.62, 0.62]));
        assert_eq!(out["evicted_keys_per_sec"], json!([18.5, 18.5]));
        assert_eq!(out["memory_used_ratio"], json!([0.91, 0.91]));
        assert_eq!(out["blocked_clients"], json!([3.0, 3.0]));

        // Sibling app deployment in same namespace must NOT inherit Redis metrics.
        let app_out = collect_cache_engine_diagnostics(
            &fake_range,
            &discovered,
            "loadtest",
            "orders-api",
            "namespace=\"loadtest\"",
            "",
            "1m",
            1000,
            1015,
            15,
        );
        assert!(app_out.is_null());
    }

    #[test]
    fn collect_mq_engine_supports_kafka_rabbitmq_and_rocketmq() {
        let kafka_metrics: HashSet<String> = [
            "kafka_consumergroup_lag",
            "kafka_topic_partition_under_replicated_partition",
            "kafka_topic_partition_current_offset",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let kafka_dep = escape_promql_regex("orders-kafka");
        let kafka_range = |expr: &str| -> Vec<Value> {
            if !expr.contains(&kafka_dep) {
                return Vec::new();
            }
            if expr.contains("max(kafka_consumergroup_lag") {
                prom_row(1000, "4.2")
            } else if expr.contains("sum(kafka_consumergroup_lag") {
                vec![json!({"metric": {}, "values": [[1000, "200"], [1015, "1850"]]})]
            } else if expr.contains("under_replicated") {
                prom_row(1000, "0")
            } else if expr.contains("current_offset") {
                prom_row(1000, "320")
            } else {
                Vec::new()
            }
        };
        let kout = collect_mq_engine_diagnostics(
            &kafka_range,
            &kafka_metrics,
            "loadtest",
            "orders-kafka",
            "namespace=\"loadtest\"",
            "",
            "1m",
            1000,
            1015,
            15,
        );
        assert_eq!(kout["engine"], "kafka");
        assert_eq!(kout["consumer_lag"], json!([200.0, 1850.0]));
        assert_eq!(kout["partition_skew_ratio"], json!([4.2, 4.2]));

        let rabbit_metrics: HashSet<String> = [
            "rabbitmq_queue_messages_ready",
            "rabbitmq_queue_messages_unacked",
            "rabbitmq_queue_messages_published_total",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let rabbit_dep = escape_promql_regex("events-rabbitmq");
        let rabbit_range = |expr: &str| -> Vec<Value> {
            if !expr.contains(&rabbit_dep) {
                return Vec::new();
            }
            if expr.contains("unacked") {
                prom_row(1000, "720")
            } else if expr.contains("max(rabbitmq_queue_messages_ready") {
                prom_row(1000, "1.5")
            } else if expr.contains("sum(rabbitmq_queue_messages_ready") {
                prom_row(1000, "1400")
            } else {
                Vec::new()
            }
        };
        let rout = collect_mq_engine_diagnostics(
            &rabbit_range,
            &rabbit_metrics,
            "loadtest",
            "events-rabbitmq",
            "namespace=\"loadtest\"",
            "",
            "1m",
            1000,
            1015,
            15,
        );
        assert_eq!(rout["engine"], "rabbitmq");
        assert_eq!(rout["unacked_messages"], json!([720.0, 720.0]));

        let rocket_metrics: HashSet<String> = [
            "rocketmq_group_diff",
            "rocketmq_send_back_nums",
            "rocketmq_group_get_nums",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let rocket_dep = escape_promql_regex("tx-rocketmq");
        let rocket_range = |expr: &str| -> Vec<Value> {
            if !expr.contains(&rocket_dep) {
                return Vec::new();
            }
            if expr.contains("max(rocketmq_group_diff") {
                prom_row(1000, "3.8")
            } else if expr.contains("sum(rocketmq_group_diff") {
                vec![json!({"metric": {}, "values": [[1000, "50"], [1015, "650"]]})]
            } else if expr.contains("rocketmq_send_back_nums") {
                prom_row(1000, "4.0")
            } else {
                Vec::new()
            }
        };
        let rkout = collect_mq_engine_diagnostics(
            &rocket_range,
            &rocket_metrics,
            "loadtest",
            "tx-rocketmq",
            "namespace=\"loadtest\"",
            "",
            "1m",
            1000,
            1015,
            15,
        );
        assert_eq!(rkout["engine"], "rocketmq");
        assert_eq!(rkout["broker_issues"], json!([4.0, 4.0]));
    }

    #[test]
    fn cache_and_mq_symptom_guards_respect_idle_drain_and_mock_rules() {
        // Low hit ratio during idle ops (<10/s) should NOT trigger false alarm.
        let idle_cache = json!({
            "engine": "redis",
            "hit_ratio_min": 0.4,
            "ops_per_sec_peak": 2.0,
            "mem_fragmentation_ratio_peak": 2.8,
            "memory_used_ratio_peak": 0.1
        });
        assert!(cache_engine_symptoms(idle_cache.as_object().unwrap()).is_empty());

        // Draining MQ backlog (negative delta) should NOT trigger high_backlog.
        let draining_mq = json!({
            "engine": "kafka",
            "consumer_lag_peak": 5000.0,
            "consumer_lag_delta": -2000.0,
            "partition_skew_ratio_peak": 1.2
        });
        assert!(mq_engine_symptoms(draining_mq.as_object().unwrap()).is_empty());

        // Mocked Redis/Kafka must never emit real engine bottleneck issues.
        let mocked = vec![json!({
            "name": "redis-mock",
            "kind": "cache",
            "mode": "mock",
            "metrics": {
                "cache_engine": {
                    "engine": "redis",
                    "evicted_keys_per_sec_peak": 50.0,
                    "memory_used_ratio_peak": 0.96
                },
                "mq_engine": {
                    "engine": "kafka",
                    "consumer_lag_peak": 5000.0,
                    "consumer_lag_delta": 1200.0
                }
            }
        })];
        assert!(detect_cache_engine_issues(&mocked).is_empty());
        assert!(detect_mq_engine_issues(&mocked).is_empty());
    }
}
