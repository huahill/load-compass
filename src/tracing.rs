//! Read-only distributed trace collection and span aggregation for LoadCompass.
//!
//! Supports standard open tracing backends without vendor lock-in:
//! - Grafana Tempo (OTLP JSON `/api/traces/{trace_id}`)
//! - Jaeger (`/api/traces/{trace_id}`)
//! - Zipkin v2 (`/api/v2/trace/{trace_id}`)
//!
//! Traces can be queried read-only via Kubernetes API Service Proxy (reusing a trusted
//! kubeconfig, zero port-forwarding) or a direct HTTP/HTTPS backend URL.

use crate::engine::send_timed_http;
use crate::i18n::{self, Lang};
use crate::observations::{require, InputError, Result};
use clap::ValueEnum;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum TraceBackend {
    /// Auto-detect Tempo / Jaeger / Zipkin response format
    #[default]
    Auto,
    /// Grafana Tempo OTLP JSON (`/api/traces/{trace_id}`)
    Tempo,
    /// Jaeger query API (`/api/traces/{trace_id}`)
    Jaeger,
    /// Zipkin v2 API (`/api/v2/trace/{trace_id}`)
    Zipkin,
}

impl TraceBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            TraceBackend::Auto => "auto",
            TraceBackend::Tempo => "tempo",
            TraceBackend::Jaeger => "jaeger",
            TraceBackend::Zipkin => "zipkin",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TraceCollectArgs {
    pub execution: PathBuf,
    pub kubeconfig: Option<PathBuf>,
    pub context: Option<String>,
    pub trace_namespace: Option<String>,
    pub trace_service: Option<String>,
    pub trace_port: Option<u16>,
    pub backend_url: Option<String>,
    pub backend: TraceBackend,
    pub limit: usize,
}

#[derive(Debug, Clone)]
pub struct NormalizedSpan {
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub service: String,
    pub operation: String,
    pub peer: Option<String>,
    pub kind: String,
    pub duration_ms: f64,
    pub error: bool,
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

fn valid_trace_id(raw: &str) -> bool {
    let s = raw.trim();
    (s.len() == 32 || s.len() == 16) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sanitize_url_path(raw: &str) -> String {
    let trimmed = raw.trim();
    let path_only = if let Ok(u) = Url::parse(trimmed) {
        u.path().to_string()
    } else {
        trimmed
            .split(['?', '#'])
            .next()
            .unwrap_or(trimmed)
            .to_string()
    };
    let clean: String = path_only.chars().take(120).collect();
    if clean.is_empty() {
        "/".into()
    } else {
        clean
    }
}

fn sanitize_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let no_qs = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    no_qs.chars().take(128).collect()
}

fn otlp_attr_str(attrs: &[Value], keys: &[&str]) -> Option<String> {
    for want in keys {
        for a in attrs {
            if a.get("key").and_then(|v| v.as_str()) == Some(*want) {
                if let Some(val) = a.get("value").and_then(|v| v.as_object()) {
                    if let Some(s) = val.get("stringValue").and_then(|v| v.as_str()) {
                        if !s.trim().is_empty() {
                            return Some(s.trim().to_string());
                        }
                    }
                    if let Some(i) = val.get("intValue") {
                        if let Some(s) = i.as_str() {
                            return Some(s.to_string());
                        }
                        if let Some(n) = i.as_i64() {
                            return Some(n.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

fn parse_u64_json(val: Option<&Value>) -> Option<u64> {
    match val {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn classify_span(
    raw_name: &str,
    raw_kind: &str,
    db_system: Option<&str>,
    db_stmt_id: Option<&str>,
    db_op: Option<&str>,
    http_method: Option<&str>,
    http_route: Option<&str>,
    http_url: Option<&str>,
    peer_service: Option<&str>,
) -> (String, String, Option<String>) {
    let clean_peer = peer_service
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_label);

    if db_system.is_some() || db_stmt_id.is_some() || db_op.is_some() {
        let op = db_stmt_id
            .filter(|s| !s.is_empty())
            .map(sanitize_label)
            .or_else(|| {
                let n = sanitize_label(raw_name);
                if !n.is_empty() {
                    Some(n)
                } else {
                    db_op.map(sanitize_label)
                }
            })
            .unwrap_or_else(|| "db.query".into());
        return ("db".into(), op, clean_peer);
    }

    let is_server = raw_kind.eq_ignore_ascii_case("server") || raw_kind == "SPAN_KIND_SERVER";
    if is_server {
        return ("http_server".into(), sanitize_label(raw_name), None);
    }

    let is_client = raw_kind.eq_ignore_ascii_case("client") || raw_kind == "SPAN_KIND_CLIENT";
    if is_client || http_url.is_some() || http_method.is_some() {
        let method = http_method.unwrap_or("HTTP").to_ascii_uppercase();
        let target_path = http_route
            .filter(|s| !s.is_empty())
            .map(sanitize_url_path)
            .or_else(|| http_url.map(sanitize_url_path))
            .unwrap_or_else(|| sanitize_label(raw_name));
        let label = format!("{method} {target_path}");
        return ("http_client".into(), sanitize_label(&label), clean_peer);
    }

    if raw_kind.eq_ignore_ascii_case("producer")
        || raw_kind.eq_ignore_ascii_case("consumer")
        || raw_kind == "SPAN_KIND_PRODUCER"
        || raw_kind == "SPAN_KIND_CONSUMER"
    {
        return ("messaging".into(), sanitize_label(raw_name), clean_peer);
    }

    ("internal".into(), sanitize_label(raw_name), clean_peer)
}

fn otlp_kind_str(v: Option<&Value>) -> &'static str {
    match v {
        Some(Value::Number(n)) => match n.as_i64() {
            Some(2) => "server",
            Some(3) => "client",
            Some(4) => "producer",
            Some(5) => "consumer",
            _ => "internal",
        },
        Some(Value::String(s)) => match s.as_str() {
            "SPAN_KIND_SERVER" | "server" | "SERVER" => "server",
            "SPAN_KIND_CLIENT" | "client" | "CLIENT" => "client",
            "SPAN_KIND_PRODUCER" | "producer" | "PRODUCER" => "producer",
            "SPAN_KIND_CONSUMER" | "consumer" | "CONSUMER" => "consumer",
            _ => "internal",
        },
        _ => "internal",
    }
}

/// Parse Grafana Tempo OTLP JSON (`/api/traces/{id}`), Jaeger (`/api/traces/{id}`),
/// or Zipkin v2 (`/api/v2/trace/{id}`) payload into normalized sanitized spans.
pub fn parse_trace_payload(
    payload: &Value,
    expected_trace_id: &str,
) -> Option<(&'static str, Vec<NormalizedSpan>)> {
    // 1. Grafana Tempo / OTLP JSON: { "batches": [ ... ] } or { "resourceSpans": [ ... ] }
    if let Some(batches) = payload
        .get("batches")
        .or_else(|| payload.get("resourceSpans"))
        .and_then(|v| v.as_array())
    {
        let mut out = Vec::new();
        for batch in batches {
            let res_attrs = batch
                .pointer("/resource/attributes")
                .and_then(|v| v.as_array())
                .map(|v| v.as_slice())
                .unwrap_or(&[]);
            let svc =
                otlp_attr_str(res_attrs, &["service.name"]).unwrap_or_else(|| "unknown".into());
            let scope_lists = batch
                .get("scopeSpans")
                .or_else(|| batch.get("instrumentationLibrarySpans"))
                .and_then(|v| v.as_array());
            let Some(scope_lists) = scope_lists else {
                continue;
            };
            for sc in scope_lists {
                let Some(spans) = sc.get("spans").and_then(|v| v.as_array()) else {
                    continue;
                };
                for sp in spans {
                    let start_ns = parse_u64_json(sp.get("startTimeUnixNano")).unwrap_or(0);
                    let end_ns = parse_u64_json(sp.get("endTimeUnixNano")).unwrap_or(start_ns);
                    let dur_ms = (end_ns.saturating_sub(start_ns) as f64) / 1_000_000.0;
                    let span_id = sp
                        .get("spanId")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let parent_id = sp
                        .get("parentSpanId")
                        .and_then(|v| v.as_str())
                        .filter(|s| {
                            !s.is_empty() && !s.chars().all(|c| c == '0' || c == 'A' || c == '=')
                        })
                        .map(|s| s.to_string());
                    let raw_name = sp.get("name").and_then(|v| v.as_str()).unwrap_or("span");
                    let raw_kind = otlp_kind_str(sp.get("kind"));
                    let attrs = sp
                        .get("attributes")
                        .and_then(|v| v.as_array())
                        .map(|v| v.as_slice())
                        .unwrap_or(&[]);
                    let db_sys = otlp_attr_str(attrs, &["db.system", "db.system.name"]);
                    let db_stmt = otlp_attr_str(attrs, &["db.statement.id", "db.operation.name"]);
                    let db_op = otlp_attr_str(attrs, &["db.operation"]);
                    let http_m =
                        otlp_attr_str(attrs, &["http.request.method", "http.method", "method"]);
                    let http_r = otlp_attr_str(attrs, &["http.route", "uri"]);
                    let http_u = otlp_attr_str(attrs, &["url.full", "http.url", "url.path"]);
                    let peer = otlp_attr_str(
                        attrs,
                        &[
                            "peer.service",
                            "server.address",
                            "client.name",
                            "net.peer.name",
                        ],
                    );
                    let (kind, op, peer_clean) = classify_span(
                        raw_name,
                        raw_kind,
                        db_sys.as_deref(),
                        db_stmt.as_deref(),
                        db_op.as_deref(),
                        http_m.as_deref(),
                        http_r.as_deref(),
                        http_u.as_deref(),
                        peer.as_deref(),
                    );
                    let status_err = matches!(
                        sp.pointer("/status/code"),
                        Some(Value::String(s)) if s == "STATUS_CODE_ERROR" || s == "ERROR"
                    ) || matches!(
                        sp.pointer("/status/code").and_then(|v| v.as_i64()),
                        Some(2)
                    ) || otlp_attr_str(attrs, &["error", "outcome"])
                        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v.contains("ERROR"));
                    out.push(NormalizedSpan {
                        trace_id: expected_trace_id.to_string(),
                        span_id,
                        parent_span_id: parent_id,
                        service: sanitize_label(&svc),
                        operation: op,
                        peer: peer_clean,
                        kind,
                        duration_ms: round3(dur_ms),
                        error: status_err,
                    });
                }
            }
        }
        return Some(("tempo", out));
    }

    // 2. Jaeger JSON: { "data": [ { "spans": [...], "processes": {...} } ] }
    if let Some(data) = payload.get("data").and_then(|v| v.as_array()) {
        let mut out = Vec::new();
        for tr in data {
            let procs = tr.get("processes").and_then(|v| v.as_object());
            let Some(spans) = tr.get("spans").and_then(|v| v.as_array()) else {
                continue;
            };
            for sp in spans {
                let pid = sp.get("processID").and_then(|v| v.as_str()).unwrap_or("");
                let svc = procs
                    .and_then(|p| p.get(pid))
                    .and_then(|p| p.get("serviceName"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                let dur_ms = sp.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0) / 1000.0;
                let span_id = sp
                    .get("spanID")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let parent_id = sp
                    .get("references")
                    .and_then(|v| v.as_array())
                    .and_then(|refs| {
                        refs.iter()
                            .find(|r| r.get("refType").and_then(|v| v.as_str()) == Some("CHILD_OF"))
                            .and_then(|r| r.get("spanID").and_then(|v| v.as_str()))
                    })
                    .map(|s| s.to_string());
                let raw_name = sp
                    .get("operationName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("span");
                let tags = sp
                    .get("tags")
                    .and_then(|v| v.as_array())
                    .map(|v| v.as_slice())
                    .unwrap_or(&[]);
                let tag_str = |keys: &[&str]| -> Option<String> {
                    for want in keys {
                        for t in tags {
                            if t.get("key").and_then(|v| v.as_str()) == Some(*want) {
                                if let Some(s) = t.get("value").and_then(|v| v.as_str()) {
                                    if !s.trim().is_empty() {
                                        return Some(s.trim().to_string());
                                    }
                                }
                            }
                        }
                    }
                    None
                };
                let raw_kind = tag_str(&["span.kind"]).unwrap_or_else(|| "internal".into());
                let (kind, op, peer_clean) = classify_span(
                    raw_name,
                    &raw_kind,
                    tag_str(&["db.system", "db.type"]).as_deref(),
                    tag_str(&["db.statement.id", "db.operation.name"]).as_deref(),
                    tag_str(&["db.operation"]).as_deref(),
                    tag_str(&["http.request.method", "http.method", "method"]).as_deref(),
                    tag_str(&["http.route", "uri"]).as_deref(),
                    tag_str(&["url.full", "http.url"]).as_deref(),
                    tag_str(&["peer.service", "server.address", "client.name"]).as_deref(),
                );
                let is_err = tags.iter().any(|t| {
                    t.get("key").and_then(|v| v.as_str()) == Some("error")
                        && (t.get("value").and_then(|v| v.as_bool()) == Some(true)
                            || t.get("value").and_then(|v| v.as_str()) == Some("true"))
                });
                out.push(NormalizedSpan {
                    trace_id: expected_trace_id.to_string(),
                    span_id,
                    parent_span_id: parent_id,
                    service: sanitize_label(svc),
                    operation: op,
                    peer: peer_clean,
                    kind,
                    duration_ms: round3(dur_ms),
                    error: is_err,
                });
            }
        }
        return Some(("jaeger", out));
    }

    // 3. Zipkin v2 JSON: [ { "traceId", "id", "parentId", "name", "duration", "localEndpoint", "tags" } ]
    if let Some(arr) = payload.as_array() {
        let mut out = Vec::new();
        for sp in arr {
            let Some(obj) = sp.as_object() else { continue };
            if !obj.contains_key("traceId") && !obj.contains_key("id") {
                continue;
            }
            let svc = obj
                .get("localEndpoint")
                .and_then(|e| e.get("serviceName"))
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let dur_ms = obj.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0) / 1000.0;
            let span_id = obj
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let parent_id = obj
                .get("parentId")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let raw_name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("span");
            let raw_kind = obj
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("internal");
            let tags = obj.get("tags").and_then(|v| v.as_object());
            let tag_str = |keys: &[&str]| -> Option<String> {
                let m = tags?;
                for want in keys {
                    if let Some(s) = m.get(*want).and_then(|v| v.as_str()) {
                        if !s.trim().is_empty() {
                            return Some(s.trim().to_string());
                        }
                    }
                }
                None
            };
            let (kind, op, peer_clean) = classify_span(
                raw_name,
                raw_kind,
                tag_str(&["db.system", "db.type"]).as_deref(),
                tag_str(&["db.statement.id", "db.operation.name"]).as_deref(),
                tag_str(&["db.operation"]).as_deref(),
                tag_str(&["http.request.method", "http.method", "method"]).as_deref(),
                tag_str(&["http.route", "uri"]).as_deref(),
                tag_str(&["url.full", "http.url"]).as_deref(),
                tag_str(&["peer.service", "server.address", "client.name"]).as_deref(),
            );
            let is_err = tags
                .and_then(|m| m.get("error"))
                .is_some_and(|v| !v.is_null() && v.as_str() != Some("false"));
            out.push(NormalizedSpan {
                trace_id: expected_trace_id.to_string(),
                span_id,
                parent_span_id: parent_id,
                service: sanitize_label(svc),
                operation: op,
                peer: peer_clean,
                kind,
                duration_ms: round3(dur_ms),
                error: is_err,
            });
        }
        if !out.is_empty() || arr.is_empty() {
            return Some(("zipkin", out));
        }
    }

    None
}

fn percentile_sorted(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let idx = ((sorted.len() as f64 * p).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    Some(round3(sorted[idx]))
}

#[derive(Default)]
struct OpAgg {
    operation: String,
    peer: Option<String>,
    kind: String,
    service: String,
    durations: Vec<f64>,
    per_trace_totals: Vec<f64>,
    per_trace_shares: Vec<f64>,
    per_trace_calls: Vec<usize>,
    error_count: usize,
}

fn summarize_op_map(map: HashMap<(String, String), OpAgg>) -> Vec<Value> {
    let mut rows: Vec<Value> = map
        .into_values()
        .map(|mut a| {
            a.durations.sort_by(|x, y| x.total_cmp(y));
            let trace_cnt = a.per_trace_calls.len().max(1);
            let call_cnt = a.durations.len();
            let avg_calls = call_cnt as f64 / trace_cnt as f64;
            let avg_single = a.durations.iter().sum::<f64>() / call_cnt.max(1) as f64;
            let avg_total_per_trace = a.per_trace_totals.iter().sum::<f64>() / trace_cnt as f64;
            let avg_share = if a.per_trace_shares.is_empty() {
                None
            } else {
                Some(round4(
                    (a.per_trace_shares.iter().sum::<f64>() / a.per_trace_shares.len() as f64)
                        .min(1.0),
                ))
            };
            json!({
                "operation": a.operation,
                "peer": a.peer,
                "kind": a.kind,
                "service": a.service,
                "trace_count": trace_cnt,
                "call_count": call_cnt,
                "avg_calls_per_trace": round3(avg_calls),
                "avg_ms": round3(avg_single),
                "p50_ms": percentile_sorted(&a.durations, 0.50),
                "p95_ms": percentile_sorted(&a.durations, 0.95),
                "max_ms": a.durations.last().copied().map(round3),
                "total_ms_per_trace_avg": round3(avg_total_per_trace),
                "share_of_trace_avg": avg_share,
                "error_count": a.error_count,
                "n_plus_one_suspect": avg_calls >= 3.0,
            })
        })
        .collect();
    rows.sort_by(|a, b| {
        let ta = a["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0);
        let tb = b["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0);
        tb.total_cmp(&ta)
    });
    rows.truncate(20);
    rows
}

/// Pure offline aggregation of normalized spans across slow-trace samples.
pub fn aggregate_traces(
    execution: &Value,
    backend_name: &str,
    queried_samples: &[Value],
    fetched: &HashMap<String, Vec<NormalizedSpan>>,
) -> Value {
    let mut overall_ops: HashMap<(String, String), OpAgg> = HashMap::new();
    let mut step_ops: BTreeMap<String, HashMap<(String, String), OpAgg>> = BTreeMap::new();
    let mut trace_summaries: Vec<Value> = Vec::new();
    let mut total_spans: usize = 0;

    for sample in queried_samples {
        let tid = sample["trace_id"].as_str().unwrap_or("");
        let step = sample["step"].as_str().unwrap_or("step").to_string();
        let client_dur_ms = sample["duration_ms"].as_f64().unwrap_or(0.0);
        let client_ttfb_ms = sample["ttfb_ms"].as_f64().unwrap_or(client_dur_ms);
        let completion_ms = sample.get("completion_ms").and_then(|v| v.as_f64());
        let terminal_ok = sample.get("terminal_ok").and_then(|v| v.as_bool());
        let timed_out = sample.get("timed_out").and_then(|v| v.as_bool());

        let spans = match fetched.get(tid) {
            Some(v) if !v.is_empty() => v,
            _ => {
                let mut row = json!({
                    "trace_id": tid,
                    "step": step,
                    "method": sample.get("method").cloned().unwrap_or(Value::Null),
                    "status": sample.get("status").cloned().unwrap_or(Value::Null),
                    "duration_ms": client_dur_ms,
                    "ttfb_ms": client_ttfb_ms,
                    "found": false,
                    "span_count": 0,
                    "top_span": Value::Null,
                });
                if let Some(c) = completion_ms {
                    row["completion_ms"] = json!(c);
                }
                if let Some(t) = terminal_ok {
                    row["terminal_ok"] = json!(t);
                }
                if let Some(to) = timed_out {
                    row["timed_out"] = json!(to);
                }
                trace_summaries.push(row);
                continue;
            }
        };

        total_spans += spans.len();
        let span_ids: HashSet<&str> = spans.iter().map(|s| s.span_id.as_str()).collect();
        let parent_ids: HashSet<&str> = spans
            .iter()
            .filter_map(|s| s.parent_span_id.as_deref())
            .collect();
        // Exclude top-level incoming HTTP server root spans and internal wrapper spans
        // that merely wrap child spans (e.g. Spring Security `secured request`),
        // so leaf DB / downstream RPC / compute spans stand out without double counting.
        let child_spans: Vec<&NormalizedSpan> = spans
            .iter()
            .filter(|s| {
                let is_root = s
                    .parent_span_id
                    .as_deref()
                    .map(|p| !span_ids.contains(p))
                    .unwrap_or(true);
                let is_root_server = is_root && s.kind == "http_server";
                let is_internal_wrapper =
                    s.kind == "internal" && parent_ids.contains(s.span_id.as_str());
                !is_root_server && !is_internal_wrapper
            })
            .collect();
        let effective_spans: Vec<&NormalizedSpan> = if child_spans.is_empty() {
            spans.iter().collect()
        } else {
            child_spans
        };

        let max_span_ms = spans.iter().map(|s| s.duration_ms).fold(0.0_f64, f64::max);
        let effective_sum_ms: f64 = effective_spans.iter().map(|s| s.duration_ms).sum();
        let trace_ref_ms = if completion_ms.is_some() {
            max_span_ms
                .max(effective_sum_ms)
                .max(client_ttfb_ms)
                .max(1.0)
        } else {
            max_span_ms.max(client_ttfb_ms).max(1.0)
        };

        struct TraceOpAcc {
            service: String,
            peer: Option<String>,
            durs: Vec<f64>,
            errs: usize,
        }
        let mut per_op_in_trace: HashMap<(String, String), TraceOpAcc> = HashMap::new();
        for sp in &effective_spans {
            let key = (sp.kind.clone(), sp.operation.clone());
            let entry = per_op_in_trace.entry(key).or_insert_with(|| TraceOpAcc {
                service: sp.service.clone(),
                peer: sp.peer.clone(),
                durs: Vec::new(),
                errs: 0,
            });
            if entry.peer.is_none() && sp.peer.is_some() {
                entry.peer = sp.peer.clone();
            }
            entry.durs.push(sp.duration_ms);
            if sp.error {
                entry.errs += 1;
            }
        }

        let mut top_span_label: Option<(String, f64)> = None;
        for ((kind, op), acc) in per_op_in_trace {
            let TraceOpAcc {
                service: svc,
                peer,
                durs,
                errs,
            } = acc;
            let sum_ms: f64 = durs.iter().sum();
            let share = (sum_ms / trace_ref_ms).min(1.0);
            if top_span_label
                .as_ref()
                .map(|(_, best)| sum_ms > *best)
                .unwrap_or(true)
            {
                top_span_label = Some((
                    format!("{op} ({} ms, {}x)", round3(sum_ms), durs.len()),
                    sum_ms,
                ));
            }
            for target_map in [&mut overall_ops, step_ops.entry(step.clone()).or_default()] {
                let agg = target_map
                    .entry((kind.clone(), op.clone()))
                    .or_insert_with(|| OpAgg {
                        operation: op.clone(),
                        peer: peer.clone(),
                        kind: kind.clone(),
                        service: svc.clone(),
                        ..Default::default()
                    });
                if agg.peer.is_none() && peer.is_some() {
                    agg.peer = peer.clone();
                }
                agg.durations.extend(durs.iter().copied());
                agg.per_trace_totals.push(sum_ms);
                agg.per_trace_shares.push(share);
                agg.per_trace_calls.push(durs.len());
                agg.error_count += errs;
            }
        }

        let mut row = json!({
            "trace_id": tid,
            "step": step,
            "method": sample.get("method").cloned().unwrap_or(Value::Null),
            "status": sample.get("status").cloned().unwrap_or(Value::Null),
            "duration_ms": client_dur_ms,
            "ttfb_ms": client_ttfb_ms,
            "found": true,
            "span_count": spans.len(),
            "top_span": top_span_label.map(|(lbl, _)| Value::String(lbl)).unwrap_or(Value::Null),
        });
        if let Some(c) = completion_ms {
            row["completion_ms"] = json!(c);
        }
        if let Some(t) = terminal_ok {
            row["terminal_ok"] = json!(t);
        }
        if let Some(to) = timed_out {
            row["timed_out"] = json!(to);
        }
        trace_summaries.push(row);
    }

    let top_spans = summarize_op_map(overall_ops);
    let n_plus_one: Vec<Value> = top_spans
        .iter()
        .filter(|r| r["n_plus_one_suspect"].as_bool() == Some(true))
        .cloned()
        .collect();
    let by_step: serde_json::Map<String, Value> = step_ops
        .into_iter()
        .map(|(st, map)| (st, Value::Array(summarize_op_map(map))))
        .collect();

    let found_traces = trace_summaries
        .iter()
        .filter(|t| t["found"].as_bool() == Some(true))
        .count();

    let backend_status = if found_traces > 0 { "ok" } else { "empty" };

    json!({
        "schema": 1,
        "level": "traces",
        "run": execution.get("run").cloned().unwrap_or(Value::Null),
        "target": execution.get("target").cloned().unwrap_or(Value::Null),
        "scenario": execution.get("scenario").cloned().unwrap_or(Value::Null),
        "backend": backend_name,
        "backend_status": backend_status,
        "backend_error": Value::Null,
        "queried_traces": queried_samples.len(),
        "found_traces": found_traces,
        "total_spans": total_spans,
        "top_spans": top_spans,
        "by_step": Value::Object(by_step),
        "n_plus_one_suspects": n_plus_one,
        "traces": trace_summaries,
    })
}

enum RawTraceFetch {
    Ok(Value),
    NotFound,
    BackendError(String),
}

fn sanitize_backend_error(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.contains("503") || low.contains("service unavailable") || low.contains("no endpoints") {
        "HTTP 503 Service Unavailable".into()
    } else if low.contains("502") || low.contains("bad gateway") {
        "HTTP 502 Bad Gateway".into()
    } else if low.contains("504") || low.contains("gateway timeout") {
        "HTTP 504 Gateway Timeout".into()
    } else if low.contains("500") || low.contains("internal server error") {
        "HTTP 500 Internal Server Error".into()
    } else if low.contains("connection refused") || low.contains("connect: connection refused") {
        "connection refused".into()
    } else if low.contains("timed out")
        || low.contains("timeout")
        || low.contains("deadline exceeded")
    {
        "request timeout".into()
    } else if low.contains("eof") || low.contains("reset by peer") || low.contains("broken pipe") {
        "connection reset".into()
    } else {
        "tracing backend unreachable".into()
    }
}

fn kubectl_get_raw_trace(kubeconfig: &Path, context: Option<&str>, path: &str) -> RawTraceFetch {
    let resolved = kubeconfig
        .canonicalize()
        .unwrap_or_else(|_| kubeconfig.to_path_buf());
    let mut cmd = Command::new("kubectl");
    cmd.arg(format!("--kubeconfig={}", resolved.display()))
        .arg("--request-timeout=15s");
    if let Some(ctx) = context {
        cmd.arg(format!("--context={ctx}"));
    }
    cmd.args(["get", "--raw", path])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = match cmd.output() {
        Ok(o) => o,
        Err(_) => return RawTraceFetch::BackendError("kubectl invocation failed".into()),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let low = stderr.to_ascii_lowercase();
        if (low.contains("not found") || low.contains("(notfound)") || low.contains("404"))
            && !low.contains("503")
            && !low.contains("service unavailable")
        {
            return RawTraceFetch::NotFound;
        }
        return RawTraceFetch::BackendError(sanitize_backend_error(&stderr));
    }
    if output.stdout.len() > 16 * 1024 * 1024 {
        return RawTraceFetch::BackendError("trace payload too large".into());
    }
    match serde_json::from_slice(&output.stdout) {
        Ok(val) => RawTraceFetch::Ok(val),
        Err(_) => RawTraceFetch::BackendError("invalid JSON response".into()),
    }
}

fn validate_k8s_name(s: &str, label: &str) -> Result<()> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-z0-9]([-a-z0-9]*[a-z0-9])?$").unwrap());
    require(
        !s.is_empty() && s.len() <= 63 && re.is_match(s),
        &format!("invalid {label}"),
    )
}

fn resolve_k8s_trace_port(
    kubeconfig: &Path,
    context: Option<&str>,
    ns: &str,
    svc: &str,
    explicit_port: Option<u16>,
) -> Result<u16> {
    if let Some(p) = explicit_port {
        return Ok(p);
    }
    let path = format!("/api/v1/namespaces/{ns}/services/{svc}");
    let doc = match kubectl_get_raw_trace(kubeconfig, context, &path) {
        RawTraceFetch::Ok(v) => v,
        _ => {
            return Err(InputError(format!(
                "failed to read tracing service {ns}/{svc}; check kubeconfig and read-only RBAC"
            )))
        }
    };
    let ports = doc
        .pointer("/spec/ports")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for preferred in [3200_u16, 16686_u16, 9411_u16, 80_u16] {
        if ports
            .iter()
            .any(|p| p.get("port").and_then(|v| v.as_u64()) == Some(preferred as u64))
        {
            return Ok(preferred);
        }
    }
    ports
        .first()
        .and_then(|p| p.get("port").and_then(|v| v.as_u64()))
        .map(|p| p as u16)
        .ok_or_else(|| InputError(format!("tracing service {ns}/{svc} exposes no TCP ports")))
}

fn query_paths_for_backend(backend: TraceBackend, trace_id: &str) -> Vec<String> {
    match backend {
        TraceBackend::Tempo | TraceBackend::Jaeger => vec![format!("/api/traces/{trace_id}")],
        TraceBackend::Zipkin => vec![format!("/api/v2/trace/{trace_id}")],
        TraceBackend::Auto => vec![
            format!("/api/traces/{trace_id}"),
            format!("/api/v2/trace/{trace_id}"),
        ],
    }
}

/// Collect slow traces from Grafana Tempo / Jaeger / Zipkin (via K8s API Service Proxy
/// or direct backend URL) using `slow_traces` recorded in `execution.json`.
pub fn collect_traces(args: &TraceCollectArgs) -> Result<Value> {
    let raw_exec = fs::read_to_string(&args.execution)
        .map_err(|_| InputError("failed to read execution.json".into()))?;
    let execution: Value = serde_json::from_str(&raw_exec)
        .map_err(|_| InputError("execution.json is not valid JSON".into()))?;
    require(
        execution.get("schema").and_then(|v| v.as_i64()) == Some(1),
        "execution.json must be a schema 1 document",
    )?;

    let all_samples: Vec<Value> = execution
        .pointer("/summary/slow_traces")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|s| {
            s.get("trace_id")
                .and_then(|v| v.as_str())
                .is_some_and(valid_trace_id)
        })
        .take(args.limit.clamp(1, 30))
        .collect();
    require(
        !all_samples.is_empty(),
        "execution.json contains no W3C slow_traces samples (ensure lc run ran without --no-trace-w3c)",
    )?;

    let use_k8s = args.kubeconfig.is_some();
    let use_url = args.backend_url.is_some();
    require(
        use_k8s ^ use_url,
        "specify either --kubeconfig (with --trace-namespace and --trace-service) or --backend-url",
    )?;

    let mut fetched: HashMap<String, Vec<NormalizedSpan>> = HashMap::new();
    let mut detected_backend: &str = args.backend.as_str();
    let mut backend_errors: usize = 0;
    let mut consecutive_backend_errors: usize = 0;
    let mut first_backend_error: Option<String> = None;

    if let Some(ref kc) = args.kubeconfig {
        let ns = args.trace_namespace.as_deref().ok_or_else(|| {
            InputError("--trace-namespace is required when using --kubeconfig".into())
        })?;
        let svc = args.trace_service.as_deref().ok_or_else(|| {
            InputError("--trace-service is required when using --kubeconfig".into())
        })?;
        validate_k8s_name(ns, "trace-namespace")?;
        validate_k8s_name(svc, "trace-service")?;
        let port = resolve_k8s_trace_port(kc, args.context.as_deref(), ns, svc, args.trace_port)?;

        'sample_loop_k8s: for sample in &all_samples {
            let tid = sample["trace_id"].as_str().unwrap_or("");
            let mut sample_hit_backend_error = false;
            for rel_path in query_paths_for_backend(args.backend, tid) {
                let proxy_path =
                    format!("/api/v1/namespaces/{ns}/services/http:{svc}:{port}/proxy{rel_path}");
                match kubectl_get_raw_trace(kc, args.context.as_deref(), &proxy_path) {
                    RawTraceFetch::Ok(payload) => {
                        consecutive_backend_errors = 0;
                        sample_hit_backend_error = false;
                        if let Some((bname, spans)) = parse_trace_payload(&payload, tid) {
                            if !spans.is_empty() {
                                detected_backend = bname;
                                fetched.insert(tid.to_string(), spans);
                                break;
                            }
                        }
                    }
                    RawTraceFetch::NotFound => {
                        consecutive_backend_errors = 0;
                        sample_hit_backend_error = false;
                    }
                    RawTraceFetch::BackendError(reason) => {
                        backend_errors += 1;
                        sample_hit_backend_error = true;
                        if first_backend_error.is_none() {
                            first_backend_error = Some(reason);
                        }
                    }
                }
            }
            if sample_hit_backend_error {
                consecutive_backend_errors += 1;
                if fetched.is_empty() && consecutive_backend_errors >= 3 {
                    break 'sample_loop_k8s;
                }
            }
        }
    } else if let Some(ref base_raw) = args.backend_url {
        let parsed = Url::parse(base_raw)
            .map_err(|_| InputError("--backend-url must be a valid http or https URL".into()))?;
        require(
            matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some(),
            "--backend-url must be a valid http or https URL",
        )?;
        let base_trimmed = base_raw.trim_end_matches('/');
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| InputError("failed to initialize async runtime".into()))?;
        'sample_loop_http: for sample in &all_samples {
            let tid = sample["trace_id"].as_str().unwrap_or("");
            let mut sample_hit_backend_error = false;
            for rel_path in query_paths_for_backend(args.backend, tid) {
                let url = format!("{base_trimmed}{rel_path}");
                let resp = rt.block_on(send_timed_http(
                    "GET",
                    &url,
                    &[("Accept".into(), "application/json".into())],
                    None,
                    Duration::from_secs(10),
                ));
                if resp.status == Some(200) {
                    consecutive_backend_errors = 0;
                    sample_hit_backend_error = false;
                    if let Ok(payload) = serde_json::from_slice::<Value>(&resp.body) {
                        if let Some((bname, spans)) = parse_trace_payload(&payload, tid) {
                            if !spans.is_empty() {
                                detected_backend = bname;
                                fetched.insert(tid.to_string(), spans);
                                break;
                            }
                        }
                    }
                } else if resp.status == Some(404) {
                    consecutive_backend_errors = 0;
                    sample_hit_backend_error = false;
                } else {
                    backend_errors += 1;
                    sample_hit_backend_error = true;
                    if first_backend_error.is_none() {
                        let reason = if let Some(code) = resp.status {
                            sanitize_backend_error(&format!("HTTP {code}"))
                        } else if let Some(ref e) = resp.error {
                            sanitize_backend_error(e)
                        } else {
                            "tracing backend unreachable".into()
                        };
                        first_backend_error = Some(reason);
                    }
                }
            }
            if sample_hit_backend_error {
                consecutive_backend_errors += 1;
                if fetched.is_empty() && consecutive_backend_errors >= 3 {
                    break 'sample_loop_http;
                }
            }
        }
    }

    let mut doc = aggregate_traces(&execution, detected_backend, &all_samples, &fetched);
    if fetched.is_empty() && backend_errors > 0 {
        doc["backend_status"] = json!("unreachable");
        doc["backend_error"] = first_backend_error
            .map(Value::String)
            .unwrap_or_else(|| json!("tracing backend unreachable"));
    }
    Ok(doc)
}

pub fn load_traces_optional(path: &Path) -> Result<Value> {
    let meta =
        fs::symlink_metadata(path).map_err(|_| InputError("traces file does not exist".into()))?;
    require(
        meta.is_file() && !meta.file_type().is_symlink(),
        "traces path must be a regular local file",
    )?;
    let raw =
        fs::read_to_string(path).map_err(|_| InputError("failed to read traces.json".into()))?;
    let doc: Value = serde_json::from_str(&raw)
        .map_err(|_| InputError("traces.json is not valid JSON".into()))?;
    require(
        doc.get("schema").and_then(|v| v.as_i64()) == Some(1)
            && doc.get("level").and_then(|v| v.as_str()) == Some("traces"),
        "traces.json must be a schema 1 LoadCompass traces document",
    )?;
    Ok(doc)
}

pub fn traces_markdown_lang(doc: &Value, lang: Lang) -> String {
    i18n::traces_markdown(doc, lang)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_traces_preserves_async_completion_and_scales_multi_step_shares() {
        let exec = json!({
            "schema": 1,
            "run": "r-async",
            "target": {"service": "ci-svc"},
            "scenario": "l2-create"
        });
        let tid = "0123456789abcdef0123456789abcdef";
        let queried = vec![json!({
            "trace_id": tid,
            "step": "create-env",
            "method": "POST",
            "status": 202,
            "duration_ms": 120.0,
            "ttfb_ms": 115.0,
            "completion_ms": 12_500.0,
            "terminal_ok": false,
            "timed_out": true
        })];
        let mut fetched: HashMap<String, Vec<NormalizedSpan>> = HashMap::new();
        fetched.insert(
            tid.into(),
            vec![
                NormalizedSpan {
                    trace_id: tid.into(),
                    span_id: "root".into(),
                    parent_span_id: None,
                    service: "ci-svc".into(),
                    operation: "POST /environments".into(),
                    kind: "http_server".into(),
                    peer: None,
                    duration_ms: 120.0,
                    error: false,
                },
                NormalizedSpan {
                    trace_id: tid.into(),
                    span_id: "wf1".into(),
                    parent_span_id: Some("root".into()),
                    service: "ci-svc".into(),
                    operation: "jfoundry.workflow.task.execute".into(),
                    kind: "internal".into(),
                    peer: None,
                    duration_ms: 2500.0,
                    error: false,
                },
                NormalizedSpan {
                    trace_id: tid.into(),
                    span_id: "sql1".into(),
                    parent_span_id: Some("wf1".into()),
                    service: "ci-svc".into(),
                    operation: "SELECT workflow_task_attempt".into(),
                    kind: "db".into(),
                    peer: Some("mysql".into()),
                    duration_ms: 2000.0,
                    error: false,
                },
                NormalizedSpan {
                    trace_id: tid.into(),
                    span_id: "http1".into(),
                    parent_span_id: Some("wf1".into()),
                    service: "ci-svc".into(),
                    operation: "POST /mks/install".into(),
                    kind: "http_client".into(),
                    peer: Some("wiremock".into()),
                    duration_ms: 500.0,
                    error: false,
                },
            ],
        );
        let doc = aggregate_traces(&exec, "tempo", &queried, &fetched);
        assert_eq!(doc["found_traces"], 1);
        assert_eq!(doc["traces"][0]["completion_ms"], 12_500.0);
        assert_eq!(doc["traces"][0]["timed_out"], true);
        let top = doc["top_spans"].as_array().expect("top_spans");
        assert_eq!(top[0]["operation"], "SELECT workflow_task_attempt");
        // Share is scaled against total traced work (2500ms) rather than clamped at 1.0 against 115ms POST TTFB.
        assert!((top[0]["share_of_trace_avg"].as_f64().unwrap() - 0.8).abs() < 0.01);
        assert!((top[1]["share_of_trace_avg"].as_f64().unwrap() - 0.2).abs() < 0.01);
    }

    #[test]
    fn sanitize_backend_error_strips_sensitive_details_and_classifies_outages() {
        assert_eq!(
            sanitize_backend_error("Error from server (ServiceUnavailable): 503 no endpoints available for service \"tempo\""),
            "HTTP 503 Service Unavailable"
        );
        assert_eq!(
            sanitize_backend_error("dial tcp 10.96.249.6:3200: connect: connection refused"),
            "connection refused"
        );
        assert_eq!(
            sanitize_backend_error("Client.Timeout exceeded while awaiting headers"),
            "request timeout"
        );
        assert_eq!(
            sanitize_backend_error("some secret kubeconfig=/Users/me/secret.yml error"),
            "tracing backend unreachable"
        );
    }
}
