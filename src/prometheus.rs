//! Prometheus query_range via Kubernetes API service proxy + multi-standard HTTP & runtime diagnostics.

use crate::cluster::CollectArgs;
use crate::observations::{
    identifier, parse_history, prom_matrix, prom_points, require, validate_config, InputError,
    RawData, Result, MIB,
};
use chrono::Utc;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::OnceLock;
use url::form_urlencoded;

const IGNORED_URI_RE: &str =
    r"/actuator.*|/health.*|/metrics|/ready.*|/live.*|.*[*].*|UNKNOWN|NOT_FOUND|REDIRECTION|root";
const SENSITIVE_URI_WORDS: [&str; 4] = ["token", "secret", "password", "credential"];

#[derive(Debug, Clone, Copy)]
pub struct HttpMetricAdapter {
    pub name: &'static str,
    pub sum_metric: Option<&'static str>,
    pub count_metric: &'static str,
    pub method_label: &'static str,
    pub route_labels: &'static [&'static str],
}

pub const HTTP_METRIC_ADAPTERS: [HttpMetricAdapter; 4] = [
    HttpMetricAdapter {
        name: "otel",
        sum_metric: Some("http_server_request_duration_seconds_sum"),
        count_metric: "http_server_request_duration_seconds_count",
        method_label: "http_request_method",
        route_labels: &["http_route"],
    },
    HttpMetricAdapter {
        name: "micrometer",
        sum_metric: Some("http_server_requests_seconds_sum"),
        count_metric: "http_server_requests_seconds_count",
        method_label: "method",
        route_labels: &["uri"],
    },
    HttpMetricAdapter {
        name: "prometheus_http",
        sum_metric: Some("http_request_duration_seconds_sum"),
        count_metric: "http_request_duration_seconds_count",
        method_label: "method",
        route_labels: &["route", "path", "handler", "uri"],
    },
    HttpMetricAdapter {
        name: "prometheus_http_total",
        sum_metric: None,
        count_metric: "http_requests_total",
        method_label: "method",
        route_labels: &["route", "path", "handler", "uri"],
    },
];

pub fn select_http_adapter(metric_names: &HashSet<String>) -> Option<HttpMetricAdapter> {
    HTTP_METRIC_ADAPTERS
        .iter()
        .copied()
        .find(|a| metric_names.contains(a.count_metric))
}

pub fn safe_endpoint_uri(raw: &str) -> Option<String> {
    let uri = raw.trim();
    if !uri.starts_with('/')
        || uri.len() > 128
        || uri.contains("://")
        || uri.contains('?')
        || uri.contains('#')
        || uri.contains('*')
        || uri.contains("..")
    {
        return None;
    }
    let lowered = uri.to_lowercase();
    if SENSITIVE_URI_WORDS.iter().any(|w| lowered.contains(w)) {
        return None;
    }
    Some(uri.to_string())
}

pub fn collect_read_endpoint_shares<F>(
    safe_instant: &F,
    scope: &str,
    member_filter: &str,
    start: i64,
    end: i64,
    adapter: Option<HttpMetricAdapter>,
) -> Vec<Value>
where
    F: Fn(&str) -> Vec<Value>,
{
    let chosen = adapter.unwrap_or(HTTP_METRIC_ADAPTERS[1]);
    let span_seconds = (end - start).max(60);
    let mut group_parts = vec![chosen.method_label];
    group_parts.extend_from_slice(chosen.route_labels);
    let group_by = group_parts.join(", ");
    let route_filter = if chosen.route_labels.len() == 1 {
        format!(",{}!~\"{IGNORED_URI_RE}\"", chosen.route_labels[0])
    } else {
        String::new()
    };
    let expr = format!(
        "sum by({group_by})(increase({}{{{scope},{}=~\"GET|HEAD|get|head\"{route_filter}}}[{span_seconds}s]){member_filter})",
        chosen.count_metric, chosen.method_label
    );
    let rows = safe_instant(&expr);
    let ignored_re = Regex::new(&format!("^(?:{IGNORED_URI_RE})$")).expect("valid regex");
    let mut totals: BTreeMap<(String, String), f64> = BTreeMap::new();
    for row in rows {
        let Some(metric) = row.get("metric").and_then(|v| v.as_object()) else {
            continue;
        };
        let Some(val_pair) = row.get("value").and_then(|v| v.as_array()) else {
            continue;
        };
        if val_pair.len() < 2 {
            continue;
        }
        let method = metric
            .get(chosen.method_label)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_uppercase();
        if method != "GET" && method != "HEAD" {
            continue;
        }
        let raw_uri = chosen
            .route_labels
            .iter()
            .find_map(|lbl| metric.get(*lbl).and_then(|v| v.as_str()));
        let Some(uri) = raw_uri.and_then(safe_endpoint_uri) else {
            continue;
        };
        if ignored_re.is_match(&uri) {
            continue;
        }
        let count = match &val_pair[1] {
            Value::String(s) => s.parse::<f64>().ok(),
            Value::Number(n) => n.as_f64(),
            _ => None,
        };
        let Some(c) = count else { continue };
        if !c.is_finite() || c <= 0.0 {
            continue;
        }
        *totals.entry((method, uri)).or_insert(0.0) += c;
    }
    if totals.is_empty() {
        return Vec::new();
    }
    let mut ranked: Vec<((String, String), f64)> = totals.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked.truncate(10);
    let grand_total: f64 = ranked.iter().map(|(_, c)| *c).sum();
    if grand_total <= 0.0 {
        return Vec::new();
    }
    ranked
        .into_iter()
        .map(|((method, uri), count)| {
            let share = (count / grand_total * 10000.0).round() / 10000.0;
            let suggested_weight = ((count / grand_total * 100.0).round() as i64).max(1);
            json!({
                "method": method,
                "uri": uri,
                "requests": (count * 100.0).round() / 100.0,
                "share": share,
                "suggested_weight": suggested_weight,
            })
        })
        .collect()
}

pub fn discover_proxy_base<F>(args: &CollectArgs, get: &F) -> Result<String>
where
    F: Fn(&CollectArgs, &str, &str) -> Result<Value>,
{
    let ns = args.prom_namespace.as_deref().unwrap_or(&args.namespace);
    let path = format!("/api/v1/namespaces/{ns}/services");
    let services: Vec<Value> = if let Some(psvc) = &args.prom_service {
        vec![get(args, &format!("{path}/{psvc}"), "Prometheus Service")?]
    } else {
        get(args, &path, "Prometheus Service")?["items"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let mut matches: BTreeSet<String> = BTreeSet::new();
    let mut non_headless: BTreeSet<String> = BTreeSet::new();
    let mut named_matches: BTreeSet<String> = BTreeSet::new();
    let mut named_non_headless: BTreeSet<String> = BTreeSet::new();
    let mut port_9090_services: BTreeSet<String> = BTreeSet::new();
    for svc in services {
        let meta = &svc["metadata"];
        let spec = &svc["spec"];
        let name = identifier(meta["name"].as_str().unwrap_or(""))?;
        let labels = meta.get("labels").and_then(|v| v.as_object());
        let selector = spec.get("selector").and_then(|v| v.as_object());
        if meta["namespace"].as_str() != Some(ns)
            || spec.get("type").and_then(|v| v.as_str()) == Some("ExternalName")
            || selector.map(|m| m.is_empty()).unwrap_or(true)
        {
            continue;
        }
        let has_port_9090 = spec["ports"].as_array().into_iter().flatten().any(|port| {
            port["port"].as_i64() == Some(9090)
                && port
                    .get("protocol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("TCP")
                    == "TCP"
        });
        if !has_port_9090 {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let is_headless = spec.get("clusterIP").and_then(|v| v.as_str()) == Some("None")
            || lower.ends_with("-operated")
            || lower.ends_with("-headless");
        if let Some(want) = &args.prom_service {
            if &name != want {
                continue;
            }
            matches.insert(name.clone());
            if !is_headless {
                non_headless.insert(name.clone());
            }
        } else {
            port_9090_services.insert(name.clone());
            if is_non_prometheus_server_service(&lower) {
                continue;
            }
            let app_k8s = labels
                .and_then(|l| l.get("app.kubernetes.io/name"))
                .and_then(|v| v.as_str());
            let app = labels.and_then(|l| l.get("app")).and_then(|v| v.as_str());
            let sel_app = selector.and_then(|s| s.get("app")).and_then(|v| v.as_str());
            let label_matched = app_k8s == Some("prometheus")
                || matches!(
                    app,
                    Some("prometheus")
                        | Some("prometheus-server")
                        | Some("kube-prometheus-stack-prometheus")
                )
                || matches!(
                    sel_app,
                    Some("prometheus")
                        | Some("prometheus-server")
                        | Some("kube-prometheus-stack-prometheus")
                );
            if label_matched {
                matches.insert(name.clone());
                if !is_headless {
                    non_headless.insert(name.clone());
                }
            } else if lower.contains("prometheus") {
                named_matches.insert(name.clone());
                if !is_headless {
                    named_non_headless.insert(name.clone());
                }
            }
        }
    }
    let pick_unique = |all: BTreeSet<String>, nh: BTreeSet<String>| -> BTreeSet<String> {
        if args.prom_service.is_none() && all.len() > 1 && nh.len() == 1 {
            nh
        } else {
            all
        }
    };
    let resolved = {
        let primary = pick_unique(matches, non_headless);
        if primary.is_empty() && args.prom_service.is_none() {
            pick_unique(named_matches, named_non_headless)
        } else {
            primary
        }
    };
    if resolved.len() != 1 {
        let msg = if resolved.len() > 1 {
            format!(
                "unable to uniquely identify Prometheus HTTP 9090 service (candidates: {}); pass --prom-service <name>",
                resolved.into_iter().collect::<Vec<_>>().join(", ")
            )
        } else if !port_9090_services.is_empty() {
            format!(
                "unable to uniquely identify Prometheus HTTP 9090 service (port 9090 services in namespace: {}); pass --prom-service <name>",
                port_9090_services.into_iter().collect::<Vec<_>>().join(", ")
            )
        } else {
            "unable to uniquely identify Prometheus HTTP 9090 service; check --prom-namespace and --prom-service".to_string()
        };
        return Err(InputError(msg));
    }
    let chosen = resolved.into_iter().next().unwrap();
    Ok(format!("{path}/http:{chosen}:9090/proxy/api/v1"))
}

fn discover<F>(args: &CollectArgs, get: &F) -> Result<String>
where
    F: Fn(&CollectArgs, &str, &str) -> Result<Value>,
{
    Ok(format!("{}/query_range?", discover_proxy_base(args, get)?))
}

fn is_non_prometheus_server_service(lower_name: &str) -> bool {
    lower_name.contains("alertmanager")
        || lower_name.contains("exporter")
        || lower_name.contains("operator")
        || lower_name.contains("adapter")
        || lower_name.contains("thanos-discovery")
        || lower_name.contains("kube-state-metrics")
}

fn membership_queries(service: &str, scope: &str) -> (String, String) {
    let owner =
        format!("kube_pod_owner{{{scope},owner_kind=\"ReplicaSet\",owner_is_controller=\"true\"}}");
    let rs = format!(
        "kube_replicaset_owner{{{scope},owner_kind=\"Deployment\",owner_name=\"{service}\",owner_is_controller=\"true\"}}"
    );
    let running = format!("(kube_pod_status_phase{{{scope},phase=\"Running\"}} == 1)");
    let pods = format!(
        "label_replace({owner},\"replicaset\",\"$1\",\"owner_name\",\"(.+)\") and on(cluster,namespace,replicaset) {rs} and on(cluster,namespace,pod) {running}"
    );
    let desired = format!("kube_deployment_spec_replicas{{{scope},deployment=\"{service}\"}}");
    (pods, desired)
}

pub(crate) fn grid_series(
    start: i64,
    end: i64,
    step: i64,
    rows: &[Value],
    combine_sum: bool,
) -> Vec<Option<f64>> {
    let size = ((end - start) / step + 1) as usize;
    let mut out: Vec<Option<f64>> = vec![None; size];
    for row in rows {
        let Some(vals) = row.get("values").and_then(|v| v.as_array()) else {
            continue;
        };
        let Ok(pts) = prom_points(start, end, step, vals) else {
            continue;
        };
        for (idx, val) in pts {
            out[idx] = match out[idx] {
                None => Some(val),
                Some(cur) if combine_sum => Some(cur + val),
                Some(cur) => Some(cur.max(val)),
            };
        }
    }
    out
}

pub(crate) fn round_series(
    series: Vec<Option<f64>>,
    digits: i32,
    cap_one: bool,
) -> Vec<Option<f64>> {
    let factor = 10.0_f64.powi(digits);
    series
        .into_iter()
        .map(|opt| {
            opt.map(|v| {
                let r = (v * factor).round() / factor;
                if cap_one {
                    r.min(1.0)
                } else {
                    r
                }
            })
        })
        .collect()
}

pub(crate) fn escape_promql_regex(raw: &str) -> String {
    regex::escape(raw).replace('\\', "\\\\")
}

#[allow(clippy::too_many_arguments)]
fn collect_diagnostics<F>(
    args: &CollectArgs,
    cfg: &mut Value,
    get: &F,
    base_api: &str,
    start: i64,
    end: i64,
    step: i64,
    scope: &str,
    pods_expr: &str,
    rate_window: &str,
) -> Value
where
    F: Fn(&CollectArgs, &str, &str) -> Result<Value>,
{
    let query_url = format!("{base_api}query_range?");
    let instant_url = format!("{base_api}query?");
    let labels_url = format!("{base_api}label/__name__/values");

    let safe_range = |expr: &str| -> Vec<Value> {
        let qs: String = form_urlencoded::Serializer::new(String::new())
            .append_pair("query", expr)
            .append_pair("start", &start.to_string())
            .append_pair("end", &end.to_string())
            .append_pair("step", &step.to_string())
            .append_pair("timeout", "15s")
            .finish();
        get(args, &format!("{query_url}{qs}"), "Prometheus diagnostic")
            .ok()
            .and_then(|p| prom_matrix(&p).ok().cloned())
            .unwrap_or_default()
    };

    let safe_instant = |expr: &str| -> Vec<Value> {
        let qs: String = form_urlencoded::Serializer::new(String::new())
            .append_pair("query", expr)
            .append_pair("time", &end.to_string())
            .append_pair("timeout", "15s")
            .finish();
        get(args, &format!("{instant_url}{qs}"), "Prometheus diagnostic")
            .ok()
            .and_then(|p| {
                if p.get("status").and_then(|v| v.as_str()) == Some("success") {
                    p.get("data")
                        .and_then(|d| d.get("result"))
                        .and_then(|r| r.as_array())
                        .cloned()
                } else {
                    None
                }
            })
            .unwrap_or_default()
    };

    let container = cfg["container"].as_str().unwrap_or("").to_string();
    let selector = format!("{{{scope},container=\"{container}\"}}");
    let member_filter = format!(" and on(cluster,namespace,pod) ({pods_expr})");
    let pod_scope = format!("{{{scope}}}");

    // 1. Historical per-container limits
    let mut limits_source: Option<&str> = None;
    let limit_rows = safe_range(&format!(
        "kube_pod_container_resource_limits{selector}{member_filter}"
    ));
    let mut cpu_lims: BTreeSet<String> = BTreeSet::new();
    let mut mem_lims: BTreeSet<String> = BTreeSet::new();
    let mut cpu_val: Option<f64> = None;
    let mut mem_val: Option<f64> = None;
    for row in &limit_rows {
        let res_name = row["metric"]["resource"].as_str().unwrap_or("");
        let Some(vals) = row["values"].as_array() else {
            continue;
        };
        let Ok(pts) = prom_points(start, end, step, vals) else {
            continue;
        };
        for (_, v) in pts {
            if v > 0.0 {
                if res_name == "cpu" {
                    let r = (v * 1e6).round() / 1e6;
                    cpu_lims.insert(format!("{r:.6}"));
                    cpu_val = Some(r);
                } else if res_name == "memory" {
                    let r = (v / MIB * 1e6).round() / 1e6;
                    mem_lims.insert(format!("{r:.6}"));
                    mem_val = Some(r);
                }
            }
        }
    }
    if cpu_lims.len() == 1 {
        if let Some(v) = cpu_val {
            cfg["cpu_limit_cores"] = json!(v);
            limits_source = Some("prometheus-historical");
        }
    }
    if mem_lims.len() == 1 {
        if let Some(v) = mem_val {
            cfg["memory_limit_mib"] = json!(v);
            limits_source = Some("prometheus-historical");
        }
    }

    // 2. Container CFS CPU throttling
    let thr_rows = safe_range(&format!(
        "sum(rate(container_cpu_cfs_throttled_periods_total{selector}[{rate_window}]){member_filter}) / sum(rate(container_cpu_cfs_periods_total{selector}[{rate_window}]){member_filter})"
    ));
    let cpu_throttling = if thr_rows.is_empty() {
        Value::Null
    } else {
        json!(round_series(
            grid_series(start, end, step, &thr_rows, false),
            4,
            true
        ))
    };

    // 3. Pod network drops
    let drop_rows = safe_range(&format!(
        "sum(rate(container_network_receive_packets_dropped_total{pod_scope}[{rate_window}]){member_filter}) + sum(rate(container_network_transmit_packets_dropped_total{pod_scope}[{rate_window}]){member_filter})"
    ));
    let network_drops = if drop_rows.is_empty() {
        Value::Null
    } else {
        json!(round_series(
            grid_series(start, end, step, &drop_rows, true),
            4,
            false
        ))
    };

    // 4. Restarts counter
    let restart_rows = safe_range(&format!(
        "sum(kube_pod_container_status_restarts_total{selector}{member_filter})"
    ));
    let restarts_total = if restart_rows.is_empty() {
        Value::Null
    } else {
        json!(round_series(
            grid_series(start, end, step, &restart_rows, false),
            4,
            false
        ))
    };

    // 5. Anonymized host node CPU saturation
    let mut host_nodes: BTreeSet<String> = BTreeSet::new();
    for row in safe_instant(&format!("kube_pod_info{pod_scope}{member_filter}")) {
        if let Some(node) = row["metric"]["node"].as_str() {
            if !node.is_empty() {
                host_nodes.insert(node.to_string());
            }
        }
    }
    let mut node_cpu_series = Value::Null;
    let mut node_iowait_series = Value::Null;
    if !host_nodes.is_empty() {
        let mut instances: BTreeSet<String> = BTreeSet::new();
        for row in safe_instant("node_uname_info") {
            let nodename = row["metric"]["nodename"].as_str().unwrap_or("");
            let inst = row["metric"]["instance"].as_str().unwrap_or("");
            if host_nodes.contains(nodename) && !inst.is_empty() {
                instances.insert(inst.to_string());
            }
        }
        if !instances.is_empty() {
            let joined = instances
                .iter()
                .map(|i| escape_promql_regex(i))
                .collect::<Vec<_>>()
                .join("|");
            let node_rows = safe_range(&format!(
                "1 - avg by(instance)(rate(node_cpu_seconds_total{{mode=\"idle\",instance=~\"{joined}\"}}[{rate_window}]))"
            ));
            if !node_rows.is_empty() {
                node_cpu_series = json!(round_series(
                    grid_series(start, end, step, &node_rows, false),
                    4,
                    true
                ));
            }
            let iowait_rows = safe_range(&format!(
                "avg by(instance)(rate(node_cpu_seconds_total{{mode=\"iowait\",instance=~\"{joined}\"}}[{rate_window}]))"
            ));
            if !iowait_rows.is_empty() {
                node_iowait_series = json!(round_series(
                    grid_series(start, end, step, &iowait_rows, false),
                    4,
                    true
                ));
            }
        }
    }

    // 6. Capability probing
    static CAP_PATTERNS: OnceLock<[(&str, Regex); 6]> = OnceLock::new();
    let caps = CAP_PATTERNS.get_or_init(|| {
        [
            ("ingress", Regex::new(r"^(?:nginx_ingress_|traefik_|envoy_http_)").unwrap()),
            ("jvm_runtime", Regex::new(r"^(?:jvm_gc_pause_|hikaricp_|tomcat_threads_)").unwrap()),
            (
                "http_app_metrics",
                Regex::new(r"^(?:http_server_request_duration_seconds_|http_server_requests_|http_request_duration_seconds_|http_requests_total$)").unwrap(),
            ),
            ("database_exporter", Regex::new(r"^(?:mysql_|pg_|postgres_|druid_|jdbc_)").unwrap()),
            ("cache_exporter", Regex::new(r"^(?:redis_|memcached_)").unwrap()),
            (
                "mq_exporter",
                Regex::new(r"^(?:kafka_consumergroup_|kafka_topic_partition_|kafka_brokers$|rabbitmq_queue_|rabbitmq_connections$|rocketmq_group_|rocketmq_consumer_|rocketmq_send_back_nums$)").unwrap(),
            ),
        ]
    });
    let mut discovered_metrics: HashSet<String> = HashSet::new();
    let mut capability_coverage = serde_json::Map::new();
    for (k, _) in caps {
        capability_coverage.insert((*k).into(), json!(false));
    }
    if let Ok(payload) = get(args, &labels_url, "Prometheus label names") {
        if payload.get("status").and_then(|v| v.as_str()) == Some("success") {
            if let Some(arr) = payload.get("data").and_then(|v| v.as_array()) {
                for m in arr.iter().filter_map(|v| v.as_str()) {
                    discovered_metrics.insert(m.to_string());
                }
                for (cap, pat) in caps {
                    let found = discovered_metrics.iter().any(|m| pat.is_match(m));
                    capability_coverage.insert((*cap).into(), json!(found));
                }
            }
        }
    }

    // 7. Auto-collect runtime & multi-standard HTTP metrics
    let mut hikari_pending = Value::Null;
    let mut hikari_active_ratio = Value::Null;
    let mut jvm_gc_pause = Value::Null;
    let mut jvm_threads_blocked = Value::Null;
    let mut jvm_threads_waiting = Value::Null;
    let mut server_http_avg_ms = Value::Null;
    let mut read_endpoint_shares: Vec<Value> = Vec::new();
    let http_adapter = select_http_adapter(&discovered_metrics);

    if capability_coverage
        .get("jvm_runtime")
        .and_then(|v| v.as_bool())
        == Some(true)
    {
        let rows = safe_range(&format!(
            "sum(hikaricp_connections_pending{pod_scope}{member_filter})"
        ));
        if !rows.is_empty() {
            hikari_pending = json!(round_series(
                grid_series(start, end, step, &rows, false),
                4,
                false
            ));
        }
        let act_rows = safe_range(&format!(
            "sum(hikaricp_connections_active{pod_scope}{member_filter}) / clamp_min(sum(hikaricp_connections_max{pod_scope}{member_filter}), 1)"
        ));
        if !act_rows.is_empty() {
            hikari_active_ratio = json!(round_series(
                grid_series(start, end, step, &act_rows, false),
                4,
                true
            ));
        }
        let gc_rows = safe_range(&format!(
            "sum(rate(jvm_gc_pause_seconds_sum{pod_scope}[{rate_window}]){member_filter})"
        ));
        if !gc_rows.is_empty() {
            jvm_gc_pause = json!(round_series(
                grid_series(start, end, step, &gc_rows, false),
                4,
                false
            ));
        }
        let blk_rows = safe_range(&format!(
            "sum(jvm_threads_states_threads{{{scope},state=\"blocked\"}}{member_filter})"
        ));
        if !blk_rows.is_empty() {
            jvm_threads_blocked = json!(round_series(
                grid_series(start, end, step, &blk_rows, false),
                4,
                false
            ));
        }
        let wait_rows = safe_range(&format!(
            "sum(jvm_threads_states_threads{{{scope},state=~\"waiting|timed-waiting\"}}{member_filter})"
        ));
        if !wait_rows.is_empty() {
            jvm_threads_waiting = json!(round_series(
                grid_series(start, end, step, &wait_rows, false),
                4,
                false
            ));
        }
    }
    if capability_coverage
        .get("http_app_metrics")
        .and_then(|v| v.as_bool())
        == Some(true)
    {
        if let Some(adapter) = http_adapter {
            if let Some(sum_m) = adapter.sum_metric {
                if discovered_metrics.contains(sum_m) {
                    let mut lat_rows = Vec::new();
                    if let Some(route_lbl) = adapter.route_labels.first() {
                        let filtered_scope =
                            format!(r#"{{{scope},{route_lbl}!~"{IGNORED_URI_RE}"}}"#);
                        lat_rows = safe_range(&format!(
                            "1000 * sum(rate({sum_m}{filtered_scope}[{rate_window}]){member_filter}) / sum(rate({}{filtered_scope}[{rate_window}]){member_filter})",
                            adapter.count_metric
                        ));
                    }
                    if lat_rows.is_empty() {
                        lat_rows = safe_range(&format!(
                            "1000 * sum(rate({sum_m}{pod_scope}[{rate_window}]){member_filter}) / sum(rate({}{pod_scope}[{rate_window}]){member_filter})",
                            adapter.count_metric
                        ));
                    }
                    if !lat_rows.is_empty() {
                        server_http_avg_ms = json!(round_series(
                            grid_series(start, end, step, &lat_rows, false),
                            3,
                            false
                        ));
                    }
                }
            }
            read_endpoint_shares = collect_read_endpoint_shares(
                &safe_instant,
                scope,
                &member_filter,
                start,
                end,
                Some(adapter),
            );
        }
    }

    let db_engine = if capability_coverage
        .get("database_exporter")
        .and_then(|v| v.as_bool())
        == Some(true)
    {
        collect_db_engine_diagnostics(
            &safe_range,
            &discovered_metrics,
            &args.namespace,
            args.deployment.as_deref().unwrap_or(""),
            scope,
            &member_filter,
            rate_window,
            start,
            end,
            step,
        )
    } else {
        Value::Null
    };

    let cache_engine = if capability_coverage
        .get("cache_exporter")
        .and_then(|v| v.as_bool())
        == Some(true)
    {
        crate::middleware::collect_cache_engine_diagnostics(
            &safe_range,
            &discovered_metrics,
            &args.namespace,
            args.deployment.as_deref().unwrap_or(""),
            scope,
            &member_filter,
            rate_window,
            start,
            end,
            step,
        )
    } else {
        Value::Null
    };

    let mq_engine = if capability_coverage
        .get("mq_exporter")
        .and_then(|v| v.as_bool())
        == Some(true)
    {
        crate::middleware::collect_mq_engine_diagnostics(
            &safe_range,
            &discovered_metrics,
            &args.namespace,
            args.deployment.as_deref().unwrap_or(""),
            scope,
            &member_filter,
            rate_window,
            start,
            end,
            step,
        )
    } else {
        Value::Null
    };

    let mut all_profiles = crate::signal_profiles::builtin_signal_profiles();
    for prof_path in &args.signal_profiles {
        if let Ok(custom) = crate::signal_profiles::load_signal_profile(prof_path) {
            all_profiles.push(custom);
        }
    }

    let middleware_engines = crate::signal_profiles::collect_profiles_of_kind(
        crate::signal_profiles::SignalKind::Middleware,
        &all_profiles,
        &safe_range,
        &discovered_metrics,
        &args.namespace,
        args.deployment.as_deref().unwrap_or(""),
        scope,
        &member_filter,
        rate_window,
        start,
        end,
        step,
    );

    let gateway_engines = crate::signal_profiles::collect_profiles_of_kind(
        crate::signal_profiles::SignalKind::Gateway,
        &all_profiles,
        &safe_range,
        &discovered_metrics,
        &args.namespace,
        args.deployment.as_deref().unwrap_or(""),
        scope,
        &member_filter,
        rate_window,
        start,
        end,
        step,
    );

    let runtime_profiles = crate::signal_profiles::collect_profiles_of_kind(
        crate::signal_profiles::SignalKind::Runtime,
        &all_profiles,
        &safe_range,
        &discovered_metrics,
        &args.namespace,
        args.deployment.as_deref().unwrap_or(""),
        scope,
        &member_filter,
        rate_window,
        start,
        end,
        step,
    );

    json!({
        "cpu_throttling_ratio": cpu_throttling,
        "network_drops_per_second": network_drops,
        "restarts_total": restarts_total,
        "host_node_cpu_ratio": node_cpu_series,
        "host_node_iowait_ratio": node_iowait_series,
        "host_node_count": host_nodes.len(),
        "limits_source": limits_source,
        "capability_coverage": capability_coverage,
        "http_metrics_adapter": http_adapter.map(|a| a.name),
        "read_endpoint_shares": read_endpoint_shares,
        "db_engine": db_engine,
        "cache_engine": cache_engine,
        "mq_engine": mq_engine,
        "middleware_engines": middleware_engines,
        "gateway_engines": gateway_engines,
        "app_runtime": {
            "hikaricp_pending": hikari_pending,
            "hikaricp_active_ratio": hikari_active_ratio,
            "jvm_gc_pause_ratio": jvm_gc_pause,
            "jvm_threads_blocked": jvm_threads_blocked,
            "jvm_threads_waiting": jvm_threads_waiting,
            "server_http_avg_ms": server_http_avg_ms,
            "runtime_profiles": runtime_profiles,
        }
    })
}

/// Auto-detect and normalize generic database engine diagnostics from standard Prometheus
/// exporters (`mysqld_exporter` for MySQL/MariaDB, `postgres_exporter` for PostgreSQL).
/// Matches both sidecar exporters in the DB Pod and standalone `<deployment>-exporter` Pods
/// in the same namespace without ever requiring database credentials.
#[allow(clippy::too_many_arguments)]
fn collect_db_engine_diagnostics<F>(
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
    let has_mysql = discovered
        .iter()
        .any(|m| m.starts_with("mysql_global_status_") || m == "mysql_up");
    let has_pg = discovered.iter().any(|m| {
        m.starts_with("pg_stat_database_") || m.starts_with("pg_stat_activity_") || m == "pg_up"
    });
    if !has_mysql && !has_pg {
        return Value::Null;
    }

    let ns_esc = namespace.replace('\\', "\\\\").replace('"', "\\\"");
    let dep_esc = escape_promql_regex(deployment);
    // Each candidate is `(label_selector, optional_postfix_filter)`.
    // Never query bare namespace scope without pod/deployment scoping, otherwise non-DB
    // workloads in the same namespace would falsely inherit a sibling DB's exporter metrics.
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
    if candidate_scopes.is_empty() {
        return Value::Null;
    }

    let query_series = |expr_fn: &dyn Fn(&str, &str) -> String, clamp01: bool| -> Value {
        for (sc, mf) in &candidate_scopes {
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
    };

    let sum_rates_expr = |metrics: &[&str], sc: &str, mf: &str| -> String {
        let present: Vec<String> = metrics
            .iter()
            .filter(|m| discovered.contains(**m))
            .map(|m| format!("sum(rate({m}{{{sc}}}[{rate_window}]){mf})"))
            .collect();
        present.join(" + ")
    };

    // Prefer the engine whose metrics actually return data for this deployment's scope.
    let engines_to_try: Vec<&str> = {
        let dep_low = deployment.to_ascii_lowercase();
        let mut order = Vec::new();
        if dep_low.contains("pg") || dep_low.contains("postgres") {
            if has_pg {
                order.push("postgresql");
            }
            if has_mysql {
                order.push("mysql");
            }
        } else {
            if has_mysql {
                order.push("mysql");
            }
            if has_pg {
                order.push("postgresql");
            }
        }
        order
    };

    for engine in engines_to_try {
        let (
            conn_ratio,
            threads_running,
            full_scan_rows,
            disk_tmp_spills,
            lock_wait_ms,
            disk_fsyncs,
            commits,
            deadlocks,
        ) = match engine {
            "mysql" => {
                let conn = if discovered.contains("mysql_global_status_threads_connected")
                    && discovered.contains("mysql_global_variables_max_connections")
                {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(mysql_global_status_threads_connected{{{sc}}}{mf}) / clamp_min(sum(mysql_global_variables_max_connections{{{sc}}}{mf}), 1)"
                            )
                        },
                        true,
                    )
                } else {
                    Value::Null
                };
                let running = if discovered.contains("mysql_global_status_threads_running") {
                    query_series(
                        &|sc, mf| format!("sum(mysql_global_status_threads_running{{{sc}}}{mf})"),
                        false,
                    )
                } else {
                    Value::Null
                };
                let full_scan = if discovered.contains("mysql_global_status_handlers_total") {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(rate(mysql_global_status_handlers_total{{{sc},handler=\"read_rnd_next\"}}[{rate_window}]){mf})"
                            )
                        },
                        false,
                    )
                } else if discovered.contains("mysql_global_status_handler_read_rnd_next") {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(rate(mysql_global_status_handler_read_rnd_next{{{sc}}}[{rate_window}]){mf})"
                            )
                        },
                        false,
                    )
                } else {
                    Value::Null
                };
                let tmp_spills = query_series(
                    &|sc, mf| {
                        sum_rates_expr(
                            &[
                                "mysql_global_status_created_tmp_files",
                                "mysql_global_status_created_tmp_disk_tables",
                                "mysql_global_status_sort_merge_passes",
                            ],
                            sc,
                            mf,
                        )
                    },
                    false,
                );
                let lock_ms = if discovered.contains("mysql_global_status_innodb_row_lock_time") {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(rate(mysql_global_status_innodb_row_lock_time{{{sc}}}[{rate_window}]){mf})"
                            )
                        },
                        false,
                    )
                } else {
                    Value::Null
                };
                let fsyncs = query_series(
                    &|sc, mf| {
                        sum_rates_expr(
                            &[
                                "mysql_global_status_innodb_os_log_fsyncs",
                                "mysql_global_status_innodb_data_fsyncs",
                            ],
                            sc,
                            mf,
                        )
                    },
                    false,
                );
                let comm = if discovered.contains("mysql_global_status_commands_total") {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(rate(mysql_global_status_commands_total{{{sc},command=\"commit\"}}[{rate_window}]){mf})"
                            )
                        },
                        false,
                    )
                } else if discovered.contains("mysql_global_status_com_commit") {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(rate(mysql_global_status_com_commit{{{sc}}}[{rate_window}]){mf})"
                            )
                        },
                        false,
                    )
                } else {
                    Value::Null
                };
                let dlocks = if discovered
                    .contains("mysql_info_schema_innodb_metrics_lock_lock_deadlocks_total")
                {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(rate(mysql_info_schema_innodb_metrics_lock_lock_deadlocks_total{{{sc}}}[{rate_window}]){mf})"
                            )
                        },
                        false,
                    )
                } else {
                    Value::Null
                };
                (
                    conn, running, full_scan, tmp_spills, lock_ms, fsyncs, comm, dlocks,
                )
            }
            "postgresql" => {
                let conn = if discovered.contains("pg_stat_activity_count")
                    && discovered.contains("pg_settings_max_connections")
                {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(pg_stat_activity_count{{{sc}}}{mf}) / clamp_min(sum(pg_settings_max_connections{{{sc}}}{mf}), 1)"
                            )
                        },
                        true,
                    )
                } else {
                    Value::Null
                };
                let running = if discovered.contains("pg_stat_activity_count") {
                    query_series(
                        &|sc, mf| {
                            format!("sum(pg_stat_activity_count{{{sc},state=\"active\"}}{mf})")
                        },
                        false,
                    )
                } else {
                    Value::Null
                };
                let full_scan = if discovered.contains("pg_stat_user_tables_seq_tup_read") {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(rate(pg_stat_user_tables_seq_tup_read{{{sc}}}[{rate_window}]){mf})"
                            )
                        },
                        false,
                    )
                } else {
                    Value::Null
                };
                let tmp_spills = if discovered.contains("pg_stat_database_temp_files") {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(rate(pg_stat_database_temp_files{{{sc}}}[{rate_window}]){mf})"
                            )
                        },
                        false,
                    )
                } else {
                    Value::Null
                };
                let lock_ms = if discovered.contains("pg_stat_activity_count") {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "1000 * sum(pg_stat_activity_count{{{sc},wait_event_type=\"Lock\"}}{mf})"
                            )
                        },
                        false,
                    )
                } else {
                    Value::Null
                };
                let fsyncs = query_series(
                    &|sc, mf| {
                        sum_rates_expr(
                            &["pg_stat_bgwriter_buffers_backend_fsync", "pg_stat_wal_sync"],
                            sc,
                            mf,
                        )
                    },
                    false,
                );
                let comm = if discovered.contains("pg_stat_database_xact_commit") {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(rate(pg_stat_database_xact_commit{{{sc}}}[{rate_window}]){mf})"
                            )
                        },
                        false,
                    )
                } else {
                    Value::Null
                };
                let dlocks = if discovered.contains("pg_stat_database_deadlocks") {
                    query_series(
                        &|sc, mf| {
                            format!(
                                "sum(rate(pg_stat_database_deadlocks{{{sc}}}[{rate_window}]){mf})"
                            )
                        },
                        false,
                    )
                } else {
                    Value::Null
                };
                (
                    conn, running, full_scan, tmp_spills, lock_ms, fsyncs, comm, dlocks,
                )
            }
            _ => continue,
        };

        let any_present = [
            &conn_ratio,
            &threads_running,
            &full_scan_rows,
            &disk_tmp_spills,
            &lock_wait_ms,
            &disk_fsyncs,
            &commits,
            &deadlocks,
        ]
        .iter()
        .any(|v| !v.is_null());

        if any_present {
            return json!({
                "engine": engine,
                "connections_active_ratio": conn_ratio,
                "threads_running": threads_running,
                "full_scan_rows_per_sec": full_scan_rows,
                "disk_tmp_spills_per_sec": disk_tmp_spills,
                "lock_wait_ms_per_sec": lock_wait_ms,
                "disk_fsyncs_per_sec": disk_fsyncs,
                "commits_per_sec": commits,
                "deadlocks_per_sec": deadlocks,
            });
        }
    }
    Value::Null
}

pub fn collect_range<F>(args: &CollectArgs, cfg: &mut Value, get: &F) -> Result<RawData>
where
    F: Fn(&CollectArgs, &str, &str) -> Result<Value>,
{
    let url = discover(args, get)?;
    let now = Utc::now().timestamp();
    let (start, end, step, rate_window) = if let Some(minutes) = args.minutes {
        let step = args.step_seconds.unwrap_or(15);
        let end = (now / step) * step;
        let span = ((minutes * 60) / step * step).max(step);
        let rw = if minutes <= 5 { "150s" } else { "3m" };
        (end - span, end, step, rw)
    } else {
        let days = args.days.unwrap_or(1);
        let step = if days <= 7 { 300 } else { 900 };
        let end = (now / step) * step;
        (end - days * 86400, end, step, "5m")
    };
    cfg["range"] = json!({"start": start, "end": end, "step_seconds": step});

    let ns = cfg["namespace"].as_str().unwrap_or("").to_string();
    let service = cfg["service"].as_str().unwrap_or("").to_string();
    let container = cfg["container"].as_str().unwrap_or("").to_string();
    let mut scope = format!("namespace=\"{ns}\"");
    if let Some(cl) = &args.cluster {
        let q = serde_json::to_string(cl).unwrap_or_else(|_| format!("\"{cl}\""));
        scope.push_str(&format!(",cluster={q}"));
    }
    let mut clusters: HashSet<Option<String>> = HashSet::new();

    let mut query = |expr: &str| -> Result<Value> {
        let qs: String = form_urlencoded::Serializer::new(String::new())
            .append_pair("query", expr)
            .append_pair("start", &start.to_string())
            .append_pair("end", &end.to_string())
            .append_pair("step", &step.to_string())
            .append_pair("timeout", "20s")
            .finish();
        let payload = get(args, &format!("{url}{qs}"), "Prometheus query_range")?;
        for row in prom_matrix(&payload)? {
            let labels = &row["metric"];
            let cl = labels
                .get("cluster")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            clusters.insert(cl);
            require(
                labels.get("namespace").and_then(|v| v.as_str()) == Some(ns.as_str())
                    && clusters.len() == 1
                    && args
                        .cluster
                        .as_ref()
                        .map(|want| clusters.contains(&Some(want.clone())))
                        .unwrap_or(true),
                "inconsistent history source labels; check namespace and --cluster",
            )?;
        }
        Ok(payload)
    };

    let (pods_expr, desired_expr) = membership_queries(&service, &scope);
    let members_payload = query(&pods_expr)?;
    let desired_payload = query(&desired_expr)?;
    let members = prom_matrix(&members_payload)?;
    let desired = prom_matrix(&desired_payload)?;
    let size = ((end - start) / step + 1) as usize;
    require(
        desired.len() == 1,
        "unable to uniquely confirm historical desired replicas; check kube-state-metrics and cluster labels",
    )?;
    let mut expected: Vec<Option<usize>> = vec![None; size];
    for (i, count) in prom_points(
        start,
        end,
        step,
        desired[0]["values"]
            .as_array()
            .ok_or_else(|| InputError("invalid historical replica count".into()))?,
    )? {
        require(
            (count - count.round()).abs() < 1e-6 && count <= 500.0,
            "invalid historical replica count",
        )?;
        expected[i] = Some(count.round() as usize);
    }
    let mut active_sets: Vec<BTreeSet<String>> = vec![BTreeSet::new(); size];
    let mut pod_names: BTreeSet<String> = BTreeSet::new();
    for row in members {
        let pod = identifier(row["metric"]["pod"].as_str().unwrap_or(""))?;
        pod_names.insert(pod.clone());
        require(
            pod_names.len() * size <= 1_000_000 && pod_names.len() <= 500,
            "too many historical replicas; shorten query range",
        )?;
        for (i, v) in prom_points(
            start,
            end,
            step,
            row["values"]
                .as_array()
                .map(|a| a.as_slice())
                .unwrap_or(&[]),
        )? {
            if (v - 1.0).abs() < 1e-6 {
                active_sets[i].insert(pod.clone());
            }
        }
    }
    require(
        active_sets.iter().any(|s| !s.is_empty()),
        "no historical Pod ownership found; check kube-state-metrics and time range",
    )?;
    let sorted_pods: Vec<String> = pod_names.into_iter().collect();
    cfg["pods"] = json!(sorted_pods);
    validate_config(cfg)?;
    let id_map: BTreeMap<&str, usize> = sorted_pods
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_str(), i))
        .collect();
    let active: Vec<Vec<usize>> = active_sets
        .into_iter()
        .map(|slot| {
            slot.iter()
                .filter_map(|p| id_map.get(p.as_str()).copied())
                .collect()
        })
        .collect();

    let selector = format!("{{{scope},container=\"{container}\"}}");
    let member_filter = format!(" and on(cluster,namespace,pod) ({pods_expr})");
    let mut expressions: BTreeMap<&str, String> = BTreeMap::new();
    expressions.insert(
        "cpu",
        format!("rate(container_cpu_usage_seconds_total{selector}[{rate_window}]){member_filter}"),
    );
    expressions.insert(
        "memory",
        format!("container_memory_working_set_bytes{selector}{member_filter}"),
    );
    if let Some(svc_lbl) = &args.service {
        let svc = format!("{{{scope},service=\"{svc_lbl}\"}}");
        if let Some(qps_c) = &args.qps_counter {
            expressions.insert(
                "qps",
                format!("sum by(cluster,namespace,service)(rate({qps_c}{svc}[{rate_window}]))"),
            );
        }
        if let Some(bl_g) = &args.backlog_gauge {
            expressions.insert("backlog", format!("{bl_g}{svc}"));
        }
    }

    let mut data = parse_history(
        cfg,
        |m| match expressions.get(m) {
            Some(expr) => Ok(Some(query(expr)?)),
            None => Ok(None),
        },
        true,
        args.service.as_deref(),
    )?;
    let has_res = ["cpu", "memory"].iter().any(|m| {
        data.series
            .get(*m)
            .map(|rows| rows.iter().any(|r| r.iter().any(|v| v.is_some())))
            .unwrap_or(false)
    });
    require(has_res, "no usable container metrics found; check cAdvisor")?;
    data.source = "prometheus-live".into();
    data.active = Some(active);
    data.expected = Some(expected);

    if args.minutes.is_some() || args.diagnostics {
        let base_api = url
            .rsplit_once("query_range?")
            .map(|(b, _)| b)
            .unwrap_or(&url);
        data.diagnostics = Some(collect_diagnostics(
            args,
            cfg,
            get,
            base_api,
            start,
            end,
            step,
            &scope,
            &pods_expr,
            rate_window,
        ));
    }
    cfg["revision"] = json!("history");
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prom_row(ts: i64, val: f64) -> Vec<Value> {
        vec![json!({
            "metric": {},
            "values": [[ts, format!("{val}")], [ts + 10, format!("{val}")]]
        })]
    }

    #[test]
    fn collect_db_engine_diagnostics_supports_mysql_standalone_and_postgres() {
        let start = 1_700_000_000;
        let end = start + 10;
        let step = 10;

        // 1. MySQL standalone exporter (empty on exact DB pod scope, matches pod=~".*mysql.*")
        let mysql_metrics: HashSet<String> = [
            "mysql_up",
            "mysql_global_status_threads_connected",
            "mysql_global_variables_max_connections",
            "mysql_global_status_threads_running",
            "mysql_global_status_handlers_total",
            "mysql_global_status_created_tmp_files",
            "mysql_global_status_sort_merge_passes",
            "mysql_global_status_innodb_row_lock_time",
            "mysql_global_status_innodb_os_log_fsyncs",
            "mysql_global_status_commands_total",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let mysql_out = collect_db_engine_diagnostics(
            &|expr: &str| {
                if !expr.contains(r#"pod=~".*mysql.*""#) {
                    return Vec::new();
                }
                if expr.contains("threads_connected") {
                    prom_row(start, 0.75)
                } else if expr.contains("threads_running") {
                    prom_row(start, 42.0)
                } else if expr.contains("read_rnd_next") {
                    prom_row(start, 125_000.0)
                } else if expr.contains("created_tmp_files") {
                    prom_row(start, 18.5)
                } else if expr.contains("innodb_row_lock_time") {
                    prom_row(start, 410.0)
                } else if expr.contains("innodb_os_log_fsyncs") {
                    prom_row(start, 240.0)
                } else if expr.contains("command=\"commit\"") {
                    prom_row(start, 210.0)
                } else {
                    Vec::new()
                }
            },
            &mysql_metrics,
            "loadtest",
            "mysql",
            r#"namespace="loadtest""#,
            r#" and on(cluster,namespace,pod) (kube_pod_info{pod=~"mysql-.*"})"#,
            "1m",
            start,
            end,
            step,
        );
        assert_eq!(mysql_out["engine"], "mysql");
        assert_eq!(mysql_out["connections_active_ratio"][0], 0.75);
        assert_eq!(mysql_out["full_scan_rows_per_sec"][0], 125_000.0);
        assert_eq!(mysql_out["disk_tmp_spills_per_sec"][0], 18.5);
        assert_eq!(mysql_out["lock_wait_ms_per_sec"][0], 410.0);
        assert_eq!(mysql_out["disk_fsyncs_per_sec"][0], 240.0);
        assert_eq!(mysql_out["commits_per_sec"][0], 210.0);

        // 1b. Non-DB deployment in the SAME namespace as mysql-exporter must NOT inherit mysql metrics
        let non_db_out = collect_db_engine_diagnostics(
            &|expr: &str| {
                // Simulate a namespace-wide mysql_exporter that only matches unscoped queries or pod=~".*mysql.*"
                if expr.contains(r#"pod=~".*mysql.*""#)
                    || (!expr.contains("and on(")
                        && !expr.contains("pod=~")
                        && !expr.contains("service=~"))
                {
                    prom_row(start, 0.75)
                } else {
                    Vec::new()
                }
            },
            &mysql_metrics,
            "loadtest",
            "wiremock",
            r#"namespace="loadtest""#,
            r#" and on(cluster,namespace,pod) (kube_pod_info{pod=~"wiremock-.*"})"#,
            "1m",
            start,
            end,
            step,
        );
        assert!(
            non_db_out.is_null(),
            "non-DB workload in same namespace must not inherit sibling mysql_exporter metrics"
        );

        // 2. PostgreSQL exporter (matched directly on sidecar member_filter scope)
        let pg_metrics: HashSet<String> = [
            "pg_up",
            "pg_stat_activity_count",
            "pg_settings_max_connections",
            "pg_stat_user_tables_seq_tup_read",
            "pg_stat_database_temp_files",
            "pg_stat_bgwriter_buffers_backend_fsync",
            "pg_stat_database_xact_commit",
            "pg_stat_database_deadlocks",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let pg_out = collect_db_engine_diagnostics(
            &|expr: &str| {
                if expr.contains("pg_settings_max_connections") {
                    prom_row(start, 0.90)
                } else if expr.contains("state=\"active\"") {
                    prom_row(start, 36.0)
                } else if expr.contains("seq_tup_read") {
                    prom_row(start, 88_000.0)
                } else if expr.contains("temp_files") {
                    prom_row(start, 14.0)
                } else if expr.contains("wait_event_type=\"Lock\"") {
                    prom_row(start, 2000.0)
                } else if expr.contains("buffers_backend_fsync") {
                    prom_row(start, 320.0)
                } else if expr.contains("xact_commit") {
                    prom_row(start, 180.0)
                } else if expr.contains("deadlocks") {
                    prom_row(start, 0.5)
                } else {
                    Vec::new()
                }
            },
            &pg_metrics,
            "staging",
            "orders-postgres",
            r#"namespace="staging""#,
            r#" and on(cluster,namespace,pod) (kube_pod_info{pod=~"orders-postgres-.*"})"#,
            "1m",
            start,
            end,
            step,
        );
        assert_eq!(pg_out["engine"], "postgresql");
        assert_eq!(pg_out["connections_active_ratio"][0], 0.9);
        assert_eq!(pg_out["full_scan_rows_per_sec"][0], 88_000.0);
        assert_eq!(pg_out["disk_tmp_spills_per_sec"][0], 14.0);
        assert_eq!(pg_out["lock_wait_ms_per_sec"][0], 2000.0);
        assert_eq!(pg_out["disk_fsyncs_per_sec"][0], 320.0);
        assert_eq!(pg_out["deadlocks_per_sec"][0], 0.5);

        // 3. Returns Null when no DB exporter metrics exist
        let empty_out = collect_db_engine_diagnostics(
            &|_| Vec::new(),
            &HashSet::new(),
            "staging",
            "api",
            r#"namespace="staging""#,
            r#" and on(cluster,namespace,pod) (kube_pod_info{pod=~"api-.*"})"#,
            "1m",
            start,
            end,
            step,
        );
        assert!(empty_out.is_null());
    }

    #[test]
    fn discover_proxy_base_supports_unlabeled_prometheus_server_and_lists_candidates() {
        use std::path::PathBuf;

        let base_args = CollectArgs {
            kubeconfig: PathBuf::from("dummy.kubeconfig"),
            context: None,
            environment: "staging".into(),
            namespace: "app-ns".into(),
            deployment: Some("api".into()),
            container: Some("api".into()),
            days: None,
            minutes: Some(5),
            step_seconds: Some(10),
            diagnostics: false,
            prom_namespace: Some("monitoring".into()),
            prom_service: None,
            cluster: None,
            service: None,
            qps_counter: None,
            backlog_gauge: None,
            signal_profiles: Vec::new(),
        };

        // 1. Unlabeled Service named `prometheus-server` with matching selector is discovered
        let svcs_unlabeled = json!({
            "items": [{
                "metadata": { "name": "prometheus-server", "namespace": "monitoring" },
                "spec": {
                    "selector": { "app": "prometheus-server" },
                    "ports": [{ "port": 9090, "protocol": "TCP" }]
                }
            }]
        });
        let url = discover_proxy_base(&base_args, &|_, _, _| Ok(svcs_unlabeled.clone())).unwrap();
        assert_eq!(
            url,
            "/api/v1/namespaces/monitoring/services/http:prometheus-server:9090/proxy/api/v1"
        );

        // 2. Unlabeled Service whose name contains `prometheus` (name fallback) is discovered
        let svcs_name_fallback = json!({
            "items": [{
                "metadata": { "name": "lab-prometheus", "namespace": "monitoring" },
                "spec": {
                    "selector": { "component": "tsdb" },
                    "ports": [{ "port": 9090, "protocol": "TCP" }]
                }
            }]
        });
        let url =
            discover_proxy_base(&base_args, &|_, _, _| Ok(svcs_name_fallback.clone())).unwrap();
        assert_eq!(
            url,
            "/api/v1/namespaces/monitoring/services/http:lab-prometheus:9090/proxy/api/v1"
        );

        // 3. Non-prometheus port-9090 service lists candidate name in error message
        let svcs_other = json!({
            "items": [{
                "metadata": { "name": "custom-metrics", "namespace": "monitoring" },
                "spec": {
                    "selector": { "app": "custom-metrics" },
                    "ports": [{ "port": 9090, "protocol": "TCP" }]
                }
            }]
        });
        let err = discover_proxy_base(&base_args, &|_, _, _| Ok(svcs_other.clone())).unwrap_err();
        assert!(
            err.0.contains("custom-metrics") && err.0.contains("--prom-service"),
            "unexpected error: {}",
            err.0
        );

        // 4. Multiple matching Prometheus services list candidates in error message
        let svcs_multi = json!({
            "items": [
                {
                    "metadata": { "name": "prom-a", "namespace": "monitoring", "labels": { "app": "prometheus" } },
                    "spec": { "selector": { "app": "prometheus" }, "ports": [{ "port": 9090 }] }
                },
                {
                    "metadata": { "name": "prom-b", "namespace": "monitoring", "labels": { "app": "prometheus" } },
                    "spec": { "selector": { "app": "prometheus" }, "ports": [{ "port": 9090 }] }
                }
            ]
        });
        let err = discover_proxy_base(&base_args, &|_, _, _| Ok(svcs_multi.clone())).unwrap_err();
        assert!(
            err.0.contains("prom-a") && err.0.contains("prom-b"),
            "unexpected error: {}",
            err.0
        );
    }
}
