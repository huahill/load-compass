//! Pure offline L1.4 / L2 / L3 performance diagnosis, 6-layer elimination audit,
//! counterexamples, and verified capacity lower bound.

use crate::i18n::{self, Lang};
use crate::observations::{METRICS, RESOURCES};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const DEPENDENCY_KINDS: [&str; 4] = ["db", "cache", "downstream_http", "queue"];

/// CLI specification for attaching an L0 `summary.json` of a dependency or sandbox mock Pod
/// (DB, cache, MQ, downstream microservice, or mock fixture) to `lc diagnose`.
#[derive(Debug, Clone)]
pub struct DepServiceSpec {
    pub name: String,
    pub kind: String,
    pub mode: String,
    pub path: PathBuf,
}

fn infer_dep_mode(name: &str) -> &'static str {
    let low = name.to_lowercase();
    if low.contains("wiremock")
        || low.contains("mock")
        || low.contains("stub")
        || low.contains("mountebank")
        || low.contains("hoverfly")
    {
        "mock"
    } else {
        "real"
    }
}

fn normalize_dep_kind(raw: &str) -> std::result::Result<&'static str, String> {
    match raw.trim().to_lowercase().as_str() {
        "db" | "database" => Ok("db"),
        "cache" => Ok("cache"),
        "queue" | "mq" | "broker" => Ok("queue"),
        "search" => Ok("search"),
        "nosql" => Ok("nosql"),
        "olap" => Ok("olap"),
        "gateway" | "ingress" | "proxy" => Ok("gateway"),
        "storage" => Ok("storage"),
        "middleware" => Ok("middleware"),
        "downstream_http" | "http" | "service" | "rpc" => Ok("downstream_http"),
        other => Err(format!(
            "unsupported dependency kind '{other}'; expected db, cache, queue, search, nosql, olap, gateway, storage, middleware, or downstream_http"
        )),
    }
}

fn normalize_dep_mode(raw: &str) -> std::result::Result<&'static str, String> {
    match raw.trim().to_lowercase().as_str() {
        "real" => Ok("real"),
        "mock" => Ok("mock"),
        other => Err(format!(
            "unsupported dependency mode '{other}'; expected real or mock"
        )),
    }
}

fn infer_dep_kind(name: &str) -> &'static str {
    let low = name.to_lowercase();
    if low.contains("mysql")
        || low.contains("postgres")
        || low.contains("pg")
        || low.contains("mariadb")
        || low.contains("oracle")
        || low.contains("sql")
        || low.contains("db")
    {
        "db"
    } else if low.contains("mongo") || low.contains("cassandra") || low.contains("scylla") {
        "nosql"
    } else if low.contains("elastic") || low.contains("opensearch") || low.contains("solr") {
        "search"
    } else if low.contains("clickhouse") || low.contains("doris") || low.contains("starrocks") {
        "olap"
    } else if low.contains("redis")
        || low.contains("valkey")
        || low.contains("memcache")
        || low.contains("cache")
    {
        "cache"
    } else if low.contains("kafka")
        || low.contains("rabbit")
        || low.contains("mosquitto")
        || low.contains("mqtt")
        || low.contains("rocketmq")
        || low.contains("nats")
        || low.contains("pulsar")
        || low.contains("queue")
        || low.contains("mq")
    {
        "queue"
    } else if low.contains("envoy")
        || low.contains("istio")
        || low.contains("nginx")
        || low.contains("traefik")
        || low.contains("apisix")
        || low.contains("kong")
        || low.contains("gateway")
        || low.contains("ingress")
    {
        "gateway"
    } else if low.contains("minio") || low.contains("etcd") || low.contains("storage") {
        "storage"
    } else {
        "downstream_http"
    }
}

pub fn parse_dep_service_spec(raw: &str) -> std::result::Result<DepServiceSpec, String> {
    let Some((lhs, rhs)) = raw.split_once('=') else {
        return Err(
            "expected NAME=PATH, NAME:KIND=PATH, NAME:mock=PATH, or NAME:KIND:MODE=PATH (e.g. mysql:db=summary.json or wiremock:mock=summary.json)".into(),
        );
    };
    let lhs = lhs.trim();
    let rhs = rhs.trim();
    if lhs.is_empty() || rhs.is_empty() {
        return Err("dependency name and summary.json path must be non-empty".into());
    }
    let parts: Vec<&str> = lhs.split(':').map(str::trim).collect();
    let (name, kind, mode) = match parts.as_slice() {
        [n] => (
            (*n).to_string(),
            infer_dep_kind(n).to_string(),
            infer_dep_mode(n).to_string(),
        ),
        [n, tag] => {
            if let Ok(m) = normalize_dep_mode(tag) {
                (
                    (*n).to_string(),
                    infer_dep_kind(n).to_string(),
                    m.to_string(),
                )
            } else {
                let k = normalize_dep_kind(tag)?;
                (
                    (*n).to_string(),
                    k.to_string(),
                    infer_dep_mode(n).to_string(),
                )
            }
        }
        [n, k_raw, m_raw] => {
            let k = normalize_dep_kind(k_raw)?;
            let m = normalize_dep_mode(m_raw)?;
            ((*n).to_string(), k.to_string(), m.to_string())
        }
        _ => {
            return Err(
                "expected NAME=PATH, NAME:KIND=PATH, NAME:mock=PATH, or NAME:KIND:MODE=PATH".into(),
            );
        }
    };
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("dependency name must be 1-64 safe identifier characters".into());
    }
    Ok(DepServiceSpec {
        name,
        kind,
        mode,
        path: PathBuf::from(rhs),
    })
}
const DEPENDENCY_MODES: [&str; 3] = ["real", "mock", "unknown"];
const DEPENDENCY_SERIES: [&str; 5] = [
    "qps",
    "error_rate",
    "latency_p95_ms",
    "saturation",
    "backlog",
];
const SNAPSHOT_SOURCES: [&str; 2] = ["kubernetes-snapshot", "kubernetes-live"];
const NON_BREACH_STOPS: [&str; 8] = [
    "stop_file",
    "user_cancelled",
    "metrics_stale",
    "timeout",
    "monitor_error",
    "k6_unavailable",
    "metrics_missing",
    "local_execution_error",
];

#[derive(Debug, Clone)]
pub struct DiagnosisInputError(pub String);

impl fmt::Display for DiagnosisInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DiagnosisInputError {}

pub type Result<T> = std::result::Result<T, DiagnosisInputError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(DiagnosisInputError(msg.into()))
}

fn short_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$").unwrap())
}

fn read_json_obj(path: &Path, label: &str) -> Result<Map<String, Value>> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| DiagnosisInputError(format!("{label} must be a regular local JSON file")))?;
    if !meta.file_type().is_file() {
        return fail(format!("{label} must be a regular local JSON file"));
    }
    let text = fs::read_to_string(path)
        .map_err(|_| DiagnosisInputError(format!("unable to parse {label}")))?;
    let val: Value = serde_json::from_str(&text)
        .map_err(|_| DiagnosisInputError(format!("unable to parse {label}")))?;
    match val {
        Value::Object(map) => Ok(map),
        _ => fail(format!("{label} must be a JSON object")),
    }
}

fn finite_number(val: &Value, label: &str, minimum: f64) -> Result<f64> {
    let Some(n) = val.as_f64() else {
        return fail(format!("{label} must be a finite number"));
    };
    if !n.is_finite() || n < minimum || n > 1e30 {
        return fail(format!("{label} is out of range"));
    }
    Ok(n)
}

fn ratio(val: &Value, label: &str, allow_zero: bool) -> Result<f64> {
    let parsed = finite_number(val, label, 0.0)?;
    if parsed > 1.0 || (!allow_zero && parsed <= 0.0) {
        return fail(format!("{label} must be between 0 and 1"));
    }
    Ok(parsed)
}

fn int_value(val: &Value, label: &str, minimum: i64) -> Result<i64> {
    let Some(n) = val.as_i64() else {
        return fail(format!("{label} must be an integer >= {minimum}"));
    };
    if n < minimum {
        return fail(format!("{label} must be an integer >= {minimum}"));
    }
    Ok(n)
}

fn short_id(val: &Value, label: &str) -> Result<String> {
    let Some(s) = val.as_str() else {
        return fail(format!("{label} must be a sanitized short identifier"));
    };
    if !short_id_re().is_match(s) {
        return fail(format!("{label} must be a sanitized short identifier"));
    }
    Ok(s.to_string())
}

fn utc_iso(seconds: Option<i64>) -> Value {
    match seconds {
        None => Value::Null,
        Some(ts) => match DateTime::<Utc>::from_timestamp(ts, 0) {
            Some(dt) => Value::String(dt.to_rfc3339()),
            None => Value::Null,
        },
    }
}

fn round_f64(value: Option<f64>, digits: i32) -> Option<f64> {
    value.map(|v| {
        let factor = 10_f64.powi(digits);
        let r = (v * factor).round() / factor;
        if r == -0.0 {
            0.0
        } else {
            r
        }
    })
}

fn round_val(value: Option<f64>, digits: i32) -> Value {
    match round_f64(value, digits) {
        Some(v) => json!(v),
        None => Value::Null,
    }
}

pub fn default_criteria() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("schema".into(), json!(1));
    m.insert("min_arrival_ratio".into(), json!(0.95));
    m.insert("max_dropped_iteration_ratio".into(), json!(0.01));
    m.insert("max_http_error_rate".into(), json!(0.0));
    m.insert("min_business_success_rate".into(), json!(1.0));
    m.insert("max_p95_latency_ms".into(), Value::Null);
    m.insert("steady_trim_seconds".into(), json!(0));
    m.insert("min_steady_seconds".into(), json!(10));
    m.insert("min_service_points".into(), json!(5));
    m.insert("max_generator_cpu_ratio".into(), json!(0.85));
    m.insert("max_generator_memory_ratio".into(), json!(0.85));
    m.insert("max_service_cpu_limit_ratio".into(), json!(0.85));
    m.insert("max_service_memory_limit_ratio".into(), json!(0.85));
    m.insert("clock_skew_tolerance_seconds".into(), json!(2));
    m
}

pub fn load_criteria(path: Option<&Path>) -> Result<Value> {
    let mut merged = default_criteria();
    let Some(p) = path else {
        return Ok(Value::Object(merged));
    };
    let raw = read_json_obj(p, "criteria")?;
    for k in raw.keys() {
        if !merged.contains_key(k) {
            return fail("criteria contains unknown fields");
        }
    }
    if let Some(s) = raw.get("schema") {
        if s.as_i64() != Some(1) {
            return fail("criteria schema must be 1");
        }
    }
    for (k, v) in raw {
        merged.insert(k, v);
    }
    merged.insert("schema".into(), json!(1));
    let v = ratio(&merged["min_arrival_ratio"], "min_arrival_ratio", false)?;
    merged.insert("min_arrival_ratio".into(), json!(v));
    let v = ratio(
        &merged["max_dropped_iteration_ratio"],
        "max_dropped_iteration_ratio",
        true,
    )?;
    merged.insert("max_dropped_iteration_ratio".into(), json!(v));
    let v = ratio(&merged["max_http_error_rate"], "max_http_error_rate", true)?;
    merged.insert("max_http_error_rate".into(), json!(v));
    let v = ratio(
        &merged["min_business_success_rate"],
        "min_business_success_rate",
        false,
    )?;
    merged.insert("min_business_success_rate".into(), json!(v));
    if !merged["max_p95_latency_ms"].is_null() {
        let p95 = finite_number(&merged["max_p95_latency_ms"], "max_p95_latency_ms", 0.0)?;
        if p95 <= 0.0 {
            return fail("max_p95_latency_ms must be positive or null");
        }
        merged.insert("max_p95_latency_ms".into(), json!(p95));
    }
    let v = int_value(&merged["steady_trim_seconds"], "steady_trim_seconds", 0)?;
    merged.insert("steady_trim_seconds".into(), json!(v));
    let v = int_value(&merged["min_steady_seconds"], "min_steady_seconds", 1)?;
    merged.insert("min_steady_seconds".into(), json!(v));
    let v = int_value(&merged["min_service_points"], "min_service_points", 1)?;
    merged.insert("min_service_points".into(), json!(v));
    for key in [
        "max_generator_cpu_ratio",
        "max_generator_memory_ratio",
        "max_service_cpu_limit_ratio",
        "max_service_memory_limit_ratio",
    ] {
        let r = ratio(&merged[key], key, false)?;
        merged.insert(key.into(), json!(r));
    }
    let v = int_value(
        &merged["clock_skew_tolerance_seconds"],
        "clock_skew_tolerance_seconds",
        0,
    )?;
    merged.insert("clock_skew_tolerance_seconds".into(), json!(v));
    Ok(Value::Object(merged))
}

fn validate_range(raw: &Value, label: &str) -> Result<(i64, i64, i64, usize)> {
    let Some(obj) = raw.as_object() else {
        return fail(format!(
            "{label}.range must contain start, end, step_seconds"
        ));
    };
    if obj.len() != 3
        || !obj.contains_key("start")
        || !obj.contains_key("end")
        || !obj.contains_key("step_seconds")
    {
        return fail(format!(
            "{label}.range must contain start, end, step_seconds"
        ));
    }
    let start = int_value(&obj["start"], &format!("{label}.range.start"), 0)?;
    let end = int_value(&obj["end"], &format!("{label}.range.end"), 1)?;
    let step = int_value(
        &obj["step_seconds"],
        &format!("{label}.range.step_seconds"),
        1,
    )?;
    if start >= end || end > 4_102_444_800 || (end - start) % step != 0 {
        return fail(format!("{label}.range must align evenly with step_seconds"));
    }
    let size = ((end - start) / step + 1) as usize;
    if size > 100_000 {
        return fail(format!("{label}.range has too many points"));
    }
    Ok((start, end, step, size))
}

pub fn load_dependencies(path: &Path) -> Result<Value> {
    let raw = read_json_obj(path, "dependencies")?;
    if raw.len() != 3
        || raw.get("schema").and_then(|v| v.as_i64()) != Some(1)
        || !raw.contains_key("range")
        || !raw.contains_key("dependencies")
    {
        return fail("dependencies must be schema 1 with range and dependencies");
    }
    let (start, end, step, size) = validate_range(&raw["range"], "dependencies")?;
    let Some(items) = raw["dependencies"].as_array() else {
        return fail("dependencies list must contain 1 to 100 entries");
    };
    if items.is_empty() || items.len() > 100 {
        return fail("dependencies list must contain 1 to 100 entries");
    }
    let mut seen = HashSet::new();
    let mut cleaned = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            return fail("dependency entry has invalid fields");
        };
        if obj.len() != 4
            || !obj.contains_key("name")
            || !obj.contains_key("kind")
            || !obj.contains_key("mode")
            || !obj.contains_key("series")
        {
            return fail("dependency entry has invalid fields");
        }
        let name = short_id(&obj["name"], "dependency.name")?;
        if !seen.insert(name.clone()) {
            return fail("dependency names must be unique");
        }
        let kind = obj["kind"].as_str().unwrap_or("");
        let mode = obj["mode"].as_str().unwrap_or("");
        if !DEPENDENCY_KINDS.contains(&kind) {
            return fail("dependency kind is invalid");
        }
        if !DEPENDENCY_MODES.contains(&mode) {
            return fail("dependency mode is invalid");
        }
        let Some(series) = obj["series"].as_object() else {
            return fail("dependency series is invalid");
        };
        if series.is_empty()
            || series
                .keys()
                .any(|k| !DEPENDENCY_SERIES.contains(&k.as_str()))
        {
            return fail("dependency series is invalid");
        }
        let mut parsed_series = Map::new();
        for (metric, vals_val) in series {
            let Some(vals) = vals_val.as_array() else {
                return fail("dependency series length must match range");
            };
            if vals.len() != size {
                return fail("dependency series length must match range");
            }
            let mut row = Vec::with_capacity(size);
            for entry in vals {
                if entry.is_null() {
                    row.push(Value::Null);
                } else if matches!(metric.as_str(), "error_rate" | "saturation") {
                    row.push(json!(ratio(
                        entry,
                        &format!("dependency.{name}.{metric}"),
                        true
                    )?));
                } else {
                    row.push(json!(finite_number(
                        entry,
                        &format!("dependency.{name}.{metric}"),
                        0.0
                    )?));
                }
            }
            parsed_series.insert(metric.clone(), Value::Array(row));
        }
        cleaned.push(json!({
            "name": name,
            "kind": kind,
            "mode": mode,
            "series": parsed_series,
        }));
    }
    Ok(json!({
        "schema": 1,
        "range": {"start": start, "end": end, "step_seconds": step},
        "dependencies": cleaned,
    }))
}

fn validate_target(raw: Option<&Value>, label: &str) -> Result<Value> {
    let Some(obj) = raw.and_then(|v| v.as_object()) else {
        return fail(format!(
            "{label} target must contain service, environment, revision"
        ));
    };
    if obj.len() != 3
        || !obj.contains_key("service")
        || !obj.contains_key("environment")
        || !obj.contains_key("revision")
    {
        return fail(format!(
            "{label} target must contain service, environment, revision"
        ));
    }
    Ok(json!({
        "service": short_id(&obj["service"], &format!("{label}.target.service"))?,
        "environment": short_id(&obj["environment"], &format!("{label}.target.environment"))?,
        "revision": short_id(&obj["revision"], &format!("{label}.target.revision"))?,
    }))
}

fn validate_latency_dict(raw: &Value, label: &str) -> Result<Value> {
    let Some(obj) = raw.as_object() else {
        return fail(format!("{label} must be an object"));
    };
    let obs = match obj.get("observed") {
        Some(v) => int_value(v, &format!("{label}.observed"), 0)?,
        None => 0,
    };
    let mut out = Map::new();
    out.insert("observed".into(), json!(obs));
    for key in ["p50", "p95", "p99", "max"] {
        match obj.get(key) {
            None | Some(Value::Null) => {
                out.insert(key.into(), Value::Null);
            }
            Some(v) => {
                out.insert(
                    key.into(),
                    json!(finite_number(v, &format!("{label}.{key}"), 0.0)?),
                );
            }
        }
    }
    Ok(Value::Object(out))
}

fn validate_metrics(path: &Path, expected_run: Option<&Value>) -> Result<Value> {
    let raw = read_json_obj(path, "metrics")?;
    if raw.get("schema").and_then(|v| v.as_i64()) != Some(1) {
        return fail("metrics schema must be 1");
    }
    if let Some(exp) = expected_run {
        if !exp.is_null() && raw.get("run") != Some(exp) {
            return fail("metrics run id does not match execution");
        }
    }
    let bucket_seconds = int_value(
        raw.get("bucket_seconds").unwrap_or(&Value::Null),
        "metrics.bucket_seconds",
        1,
    )?;
    let Some(buckets) = raw.get("buckets").and_then(|v| v.as_array()) else {
        return fail("metrics buckets must be a list");
    };
    let mut prev_ts: i64 = -1;
    let mut cleaned_buckets = Vec::with_capacity(buckets.len());
    for b in buckets {
        let Some(obj) = b.as_object() else {
            return fail("metrics bucket must be an object");
        };
        let ts = int_value(
            obj.get("ts").unwrap_or(&Value::Null),
            "metrics.bucket.ts",
            0,
        )?;
        if ts <= prev_ts {
            return fail("metrics buckets must have strictly increasing timestamps");
        }
        prev_ts = ts;
        let peak_vus = match obj.get("peak_vus") {
            None | Some(Value::Null) => Value::Null,
            Some(v) => json!(int_value(v, "bucket.peak_vus", 0)?),
        };
        let lat_raw = obj
            .get("latency_ms")
            .cloned()
            .unwrap_or_else(|| json!({"observed": 0}));
        let z = json!(0);
        cleaned_buckets.push(json!({
            "ts": ts,
            "iterations": int_value(obj.get("iterations").unwrap_or(&z), "bucket.iterations", 0)?,
            "dropped_iterations": int_value(obj.get("dropped_iterations").unwrap_or(&z), "bucket.dropped_iterations", 0)?,
            "requests": int_value(obj.get("requests").unwrap_or(&z), "bucket.requests", 0)?,
            "http_failed": int_value(obj.get("http_failed").unwrap_or(&z), "bucket.http_failed", 0)?,
            "business_ok_requests": int_value(obj.get("business_ok_requests").unwrap_or(&z), "bucket.business_ok_requests", 0)?,
            "business_failed_requests": int_value(obj.get("business_failed_requests").unwrap_or(&z), "bucket.business_failed_requests", 0)?,
            "business_ok_iterations": int_value(obj.get("business_ok_iterations").unwrap_or(&z), "bucket.business_ok_iterations", 0)?,
            "business_failed_iterations": int_value(obj.get("business_failed_iterations").unwrap_or(&z), "bucket.business_failed_iterations", 0)?,
            "peak_vus": peak_vus,
            "latency_ms": validate_latency_dict(&lat_raw, "bucket.latency_ms")?,
        }));
    }
    let default_hr = json!({"source": "unavailable", "samples": []});
    let hr_val = raw.get("generator_headroom").unwrap_or(&default_hr);
    let Some(hr_obj) = hr_val.as_object() else {
        return fail("metrics generator_headroom is invalid");
    };
    let source = hr_obj
        .get("source")
        .and_then(|v| v.as_str())
        .unwrap_or("unavailable");
    if source.is_empty() {
        return fail("metrics generator_headroom.source is invalid");
    }
    let samples_arr = match hr_obj.get("samples") {
        None => &[][..],
        Some(v) => match v.as_array() {
            Some(a) => a.as_slice(),
            None => return fail("metrics generator_headroom is invalid"),
        },
    };
    let mut cleaned_samples = Vec::with_capacity(samples_arr.len());
    for s in samples_arr {
        let Some(so) = s.as_object() else {
            return fail("headroom sample must be an object");
        };
        let ts = int_value(so.get("ts").unwrap_or(&Value::Null), "headroom.ts", 0)?;
        let cpu = match so.get("cpu_ratio") {
            None | Some(Value::Null) => Value::Null,
            Some(v) => json!(ratio(v, "headroom.cpu_ratio", true)?),
        };
        let mem = match so.get("memory_ratio") {
            None | Some(Value::Null) => Value::Null,
            Some(v) => json!(ratio(v, "headroom.memory_ratio", true)?),
        };
        cleaned_samples.push(json!({"ts": ts, "cpu_ratio": cpu, "memory_ratio": mem}));
    }
    Ok(json!({
        "schema": 1,
        "run": raw.get("run").cloned().unwrap_or(Value::Null),
        "bucket_seconds": bucket_seconds,
        "buckets": cleaned_buckets,
        "generator_headroom": {"source": source, "samples": cleaned_samples},
    }))
}

fn validate_execution(path: &Path) -> Result<(Value, Option<Value>)> {
    let mut raw = read_json_obj(path, "execution")?;
    if raw.get("schema").and_then(|v| v.as_i64()) != Some(1) {
        return fail("execution schema must be 1");
    }
    let target = validate_target(raw.get("target"), "execution")?;
    let scenario = short_id(
        raw.get("scenario").unwrap_or(&Value::Null),
        "execution.scenario",
    )?;
    let status = raw.get("status").and_then(|v| v.as_str()).unwrap_or("");
    if status.is_empty() {
        return fail("execution status is required");
    }
    let Some(load) = raw.get("load").and_then(|v| v.as_object()) else {
        return fail("execution load is required");
    };
    for key in [
        "iterations_per_second",
        "duration_seconds",
        "iterations",
        "max_concurrency",
        "request_count",
        "requests_per_iteration",
    ] {
        int_value(
            load.get(key).unwrap_or(&Value::Null),
            &format!("execution.load.{key}"),
            1,
        )?;
    }
    if let Some(win) = raw.get("window") {
        if !win.is_null() {
            let Some(wo) = win.as_object() else {
                return fail("execution window must be an object or null");
            };
            let s_unix = int_value(
                wo.get("started_unix").unwrap_or(&Value::Null),
                "execution.window.started_unix",
                0,
            )?;
            let e_unix = int_value(
                wo.get("ended_unix").unwrap_or(&Value::Null),
                "execution.window.ended_unix",
                0,
            )?;
            if e_unix < s_unix {
                return fail("execution window ended_unix precedes started_unix");
            }
            let default_dur = json!(e_unix - s_unix);
            finite_number(
                wo.get("actual_duration_seconds").unwrap_or(&default_dur),
                "execution.window.actual_duration_seconds",
                0.0,
            )?;
        }
    }
    let mut metrics_doc = None;
    if let Some(mf_val) = raw.get("metrics_file") {
        if !mf_val.is_null() {
            let Some(mf) = mf_val.as_str() else {
                return fail("execution metrics_file must be a plain sibling filename");
            };
            if mf.is_empty()
                || mf == "."
                || mf == ".."
                || Path::new(mf).file_name().and_then(|s| s.to_str()) != Some(mf)
            {
                return fail("execution metrics_file must be a plain sibling filename");
            }
            let mp = path.parent().unwrap_or_else(|| Path::new(".")).join(mf);
            metrics_doc = Some(validate_metrics(&mp, raw.get("run"))?);
        }
    }
    raw.insert("target".into(), target);
    raw.insert("scenario".into(), json!(scenario));
    Ok((Value::Object(raw), metrics_doc))
}

fn validate_service(path: &Path, expected_target: Option<&Value>) -> Result<Value> {
    let raw = read_json_obj(path, "service summary")?;
    if raw.get("schema").and_then(|v| v.as_i64()) != Some(1)
        || raw.get("level").and_then(|v| v.as_str()) != Some("L0")
    {
        return fail("service summary must be an L0 schema 1 document");
    }
    let target = validate_target(raw.get("target"), "service")?;
    if let Some(exp) = expected_target {
        if target["service"] != exp["service"] || target["environment"] != exp["environment"] {
            return fail(format!(
                "service observation target ({}/{}) does not match execution target ({}/{})",
                target["service"].as_str().unwrap_or(""),
                target["environment"].as_str().unwrap_or(""),
                exp["service"].as_str().unwrap_or(""),
                exp["environment"].as_str().unwrap_or("")
            ));
        }
        if target["revision"] != exp["revision"] {
            let live_history_match = raw.get("source").and_then(|v| v.as_str())
                == Some("prometheus-live")
                && target["revision"].as_str() == Some("history")
                && raw.get("deployment").and_then(|d| d.get("revision")) == Some(&exp["revision"]);
            if !live_history_match {
                let obs_rev = target["revision"].as_str().unwrap_or("");
                let exp_rev = exp["revision"].as_str().unwrap_or("");
                let dep_rev = raw
                    .get("deployment")
                    .and_then(|d| d.get("revision"))
                    .and_then(|v| v.as_str());
                return match dep_rev {
                    Some(dr) if obs_rev == "history" => fail(format!(
                        "service observation revision (\"{obs_rev}\", deployment.revision=\"{dr}\") does not match execution target revision (\"{exp_rev}\")"
                    )),
                    _ => fail(format!(
                        "service observation revision (\"{obs_rev}\") does not match execution target revision (\"{exp_rev}\")"
                    )),
                };
            }
        }
    }
    if raw
        .get("source")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .is_empty()
    {
        return fail("service summary source is required");
    }
    if !raw
        .get("replicas")
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty())
    {
        return fail("service summary replicas are invalid");
    }
    let Some(service) = raw.get("service").and_then(|v| v.as_object()) else {
        return fail("service summary service block is invalid");
    };
    if let Some(rng) = raw.get("range") {
        if !rng.is_null() {
            let (_, _, _, size) = validate_range(rng, "service")?;
            for (metric, block) in service {
                if !METRICS.contains(&metric.as_str()) {
                    continue;
                }
                let Some(vals) = block.get("values").and_then(|v| v.as_array()) else {
                    return fail(format!("service.{metric}.values is invalid"));
                };
                if vals.len() != size {
                    return fail(format!(
                        "service.{metric}.values length does not match range"
                    ));
                }
                for pt in vals {
                    if !pt.is_null() {
                        finite_number(pt, &format!("service.{metric}"), 0.0)?;
                    }
                }
            }
        }
    }
    Ok(Value::Object(raw))
}

fn slice_series(
    values: &[Value],
    start: i64,
    step: i64,
    win_start: i64,
    win_end: i64,
    mode: &str,
) -> Vec<(i64, Option<f64>)> {
    let mut out = Vec::new();
    for (idx, val) in values.iter().enumerate() {
        let ts = start + (idx as i64) * step;
        let matched = match mode {
            "load" => ts >= win_start && ts <= win_end,
            "pre" => ts < win_start,
            "recovery" => ts > win_end,
            _ => false,
        };
        if matched {
            out.push((ts, val.as_f64()));
        }
    }
    out
}

fn window_stats(points: &[(i64, Option<f64>)]) -> Value {
    let valid: Vec<f64> = points.iter().filter_map(|(_, v)| *v).collect();
    let peak = valid.iter().copied().fold(None::<f64>, |acc, x| {
        Some(match acc {
            Some(m) => m.max(x),
            None => x,
        })
    });
    let mean = if valid.is_empty() {
        None
    } else {
        Some(valid.iter().sum::<f64>() / valid.len() as f64)
    };
    let last = valid.last().copied();
    json!({
        "expected": points.len(),
        "observed": valid.len(),
        "peak": round_val(peak, 4),
        "mean": round_val(mean, 4),
        "last": round_val(last, 4),
    })
}

fn add_counterexample(
    items: &mut Vec<Value>,
    code: &str,
    severity: &str,
    metric: &str,
    observed: Value,
    threshold: Value,
    message: impl Into<String>,
) {
    items.push(json!({
        "code": code,
        "severity": severity,
        "metric": metric,
        "observed": observed,
        "threshold": threshold,
        "message": message.into(),
    }));
}

fn analyze_service_diagnostics(
    raw_diag: Option<&Value>,
    start: i64,
    step: i64,
    load_start: i64,
    load_end: i64,
) -> Value {
    let Some(diag) = raw_diag.and_then(|v| v.as_object()) else {
        return json!({
            "available": false,
            "cpu_throttling_peak": Value::Null,
            "network_drops_peak": Value::Null,
            "restarts_delta": Value::Null,
            "host_node_cpu_peak": Value::Null,
            "host_node_iowait_peak": Value::Null,
            "host_node_count": 0,
            "limits_source": Value::Null,
            "capability_coverage": {},
            "db_engine": Value::Null,
            "cache_engine": Value::Null,
            "mq_engine": Value::Null,
            "middleware_engines": [],
            "gateway_engines": [],
            "runtime_profiles": [],
            "hikaricp_pending_peak": Value::Null,
            "hikaricp_active_ratio_peak": Value::Null,
            "jvm_gc_pause_peak": Value::Null,
            "jvm_threads_blocked_peak": Value::Null,
            "jvm_threads_waiting_peak": Value::Null,
            "server_http_avg_ms_peak": Value::Null,
        });
    };

    let peak_of = |series: Option<&Value>| -> Option<f64> {
        let arr = series?.as_array()?;
        let pts = slice_series(arr, start, step, load_start, load_end, "load");
        let peak = pts
            .iter()
            .filter_map(|(_, v)| *v)
            .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));
        round_f64(peak, 4)
    };

    let mut restarts_delta: Option<f64> = None;
    if let Some(arr) = diag.get("restarts_total").and_then(|v| v.as_array()) {
        let pts = slice_series(arr, start, step, load_start, load_end, "load");
        let valid: Vec<f64> = pts.iter().filter_map(|(_, v)| *v).collect();
        if valid.len() >= 2 {
            restarts_delta = round_f64(Some((valid[valid.len() - 1] - valid[0]).max(0.0)), 4);
        } else if valid.len() == 1 {
            restarts_delta = Some(0.0);
        }
    }

    let app_rt = diag.get("app_runtime").and_then(|v| v.as_object());
    let mut cap_cov = Map::new();
    if let Some(c) = diag.get("capability_coverage").and_then(|v| v.as_object()) {
        for (k, v) in c {
            cap_cov.insert(k.clone(), json!(v.as_bool().unwrap_or(false)));
        }
    }

    let db_eng_summary = diag
        .get("db_engine")
        .and_then(|v| v.as_object())
        .map(|db| {
            json!({
                "engine": db.get("engine").cloned().unwrap_or(Value::Null),
                "connections_active_ratio_peak": peak_of(db.get("connections_active_ratio")),
                "threads_running_peak": peak_of(db.get("threads_running")),
                "full_scan_rows_per_sec_peak": peak_of(db.get("full_scan_rows_per_sec")),
                "disk_tmp_spills_per_sec_peak": peak_of(db.get("disk_tmp_spills_per_sec")),
                "lock_wait_ms_per_sec_peak": peak_of(db.get("lock_wait_ms_per_sec")),
                "disk_fsyncs_per_sec_peak": peak_of(db.get("disk_fsyncs_per_sec")),
                "commits_per_sec_peak": peak_of(db.get("commits_per_sec")),
                "deadlocks_per_sec_peak": peak_of(db.get("deadlocks_per_sec")),
            })
        })
        .unwrap_or(Value::Null);

    let cache_eng_summary = crate::middleware::summarize_cache_engine(
        diag.get("cache_engine"),
        start,
        step,
        load_start,
        load_end,
    );
    let mq_eng_summary = crate::middleware::summarize_mq_engine(
        diag.get("mq_engine"),
        start,
        step,
        load_start,
        load_end,
    );
    let mw_engines_summary = crate::signal_profiles::summarize_signal_profiles(
        diag.get("middleware_engines"),
        start,
        step,
        load_start,
        load_end,
    );
    let gw_engines_summary = crate::signal_profiles::summarize_signal_profiles(
        diag.get("gateway_engines"),
        start,
        step,
        load_start,
        load_end,
    );
    let rt_profiles_raw = app_rt
        .and_then(|a| a.get("runtime_profiles"))
        .or_else(|| diag.get("runtime_profiles"));
    let rt_profiles_summary = crate::signal_profiles::summarize_signal_profiles(
        rt_profiles_raw,
        start,
        step,
        load_start,
        load_end,
    );

    json!({
        "available": true,
        "cpu_throttling_peak": peak_of(diag.get("cpu_throttling_ratio")),
        "network_drops_peak": peak_of(diag.get("network_drops_per_second")),
        "restarts_delta": restarts_delta,
        "host_node_cpu_peak": peak_of(diag.get("host_node_cpu_ratio")),
        "host_node_iowait_peak": peak_of(diag.get("host_node_iowait_ratio")),
        "host_node_count": diag.get("host_node_count").and_then(|v| v.as_i64()).unwrap_or(0),
        "limits_source": diag.get("limits_source").cloned().unwrap_or(Value::Null),
        "capability_coverage": cap_cov,
        "db_engine": db_eng_summary,
        "cache_engine": cache_eng_summary,
        "mq_engine": mq_eng_summary,
        "middleware_engines": mw_engines_summary,
        "gateway_engines": gw_engines_summary,
        "runtime_profiles": rt_profiles_summary,
        "hikaricp_pending_peak": peak_of(app_rt.and_then(|a| a.get("hikaricp_pending"))),
        "hikaricp_active_ratio_peak": peak_of(app_rt.and_then(|a| a.get("hikaricp_active_ratio"))),
        "jvm_gc_pause_peak": peak_of(app_rt.and_then(|a| a.get("jvm_gc_pause_ratio"))),
        "jvm_threads_blocked_peak": peak_of(app_rt.and_then(|a| a.get("jvm_threads_blocked"))),
        "jvm_threads_waiting_peak": peak_of(app_rt.and_then(|a| a.get("jvm_threads_waiting"))),
        "server_http_avg_ms_peak": peak_of(app_rt.and_then(|a| a.get("server_http_avg_ms"))),
    })
}

fn analyze_service(
    service_doc: Option<&Value>,
    load_start: Option<i64>,
    load_end: Option<i64>,
    criteria: &Value,
    gaps: &mut BTreeSet<String>,
    counterexamples: &mut Vec<Value>,
    lang: Lang,
) -> (Value, Value, bool) {
    let Some(sdoc) = service_doc else {
        gaps.insert("service_unobserved".into());
        add_counterexample(
            counterexamples,
            "SERVICE_UNOBSERVED",
            "invalidates_bound",
            "service",
            Value::Null,
            json!("L0 range summary required"),
            i18n::ce_msg("SERVICE_UNOBSERVED", lang),
        );
        return (
            json!({"status": "unobserved", "source": Value::Null, "metrics": {}}),
            json!({"observed": false, "recovered": Value::Null, "details": []}),
            false,
        );
    };

    let source = sdoc["source"].as_str().unwrap_or("");
    let rng = sdoc.get("range").filter(|v| !v.is_null());
    if rng.is_none() || SNAPSHOT_SOURCES.contains(&source) {
        gaps.insert("service_snapshot_only".into());
        add_counterexample(
            counterexamples,
            "SERVICE_SNAPSHOT_ONLY",
            "invalidates_bound",
            "service.source",
            json!(source),
            json!("ranged time-series"),
            i18n::ce_msg("SERVICE_SNAPSHOT_ONLY", lang),
        );
        return (
            json!({"status": "snapshot_only", "source": source, "metrics": {}}),
            json!({"observed": false, "recovered": Value::Null, "details": []}),
            false,
        );
    }

    let rng = rng.unwrap();
    let (Some(l_start), Some(l_end)) = (load_start, load_end) else {
        return (
            json!({"status": "unaligned", "source": source, "range": rng, "metrics": {}}),
            json!({"observed": false, "recovered": Value::Null, "details": []}),
            false,
        );
    };

    let start = rng["start"].as_i64().unwrap();
    let end = rng["end"].as_i64().unwrap();
    let step = rng["step_seconds"].as_i64().unwrap();
    let overlap_start = l_start.max(start);
    let overlap_end = l_end.min(end);
    let limits_per = sdoc.get("limits_per_replica").and_then(|v| v.as_object());
    let mut replica_count = sdoc["replicas"]
        .as_array()
        .map(|a| a.len() as i64)
        .unwrap_or(0);

    if let Some(exp_arr) = sdoc
        .get("replica_history")
        .and_then(|v| v.get("expected"))
        .and_then(|v| v.as_array())
    {
        let exp_pts = slice_series(exp_arr, start, step, l_start, l_end, "load");
        let valid_exp: BTreeSet<i64> = exp_pts
            .iter()
            .filter_map(|(_, v)| v.map(|x| x as i64))
            .collect();
        if !valid_exp.is_empty() {
            let unique_exp: Vec<i64> = valid_exp.into_iter().collect();
            replica_count = *unique_exp.last().unwrap();
            if unique_exp.len() > 1 {
                gaps.insert("service_replica_changed".into());
                add_counterexample(
                    counterexamples,
                    "SERVICE_METRICS_GAP",
                    "invalidates_bound",
                    "service.replica_history.expected",
                    json!(unique_exp),
                    json!("constant replica count in load window"),
                    i18n::ce_msg("SERVICE_REPLICA_CHANGED", lang),
                );
            }
        }
    }

    let service_series = sdoc["service"].as_object().unwrap();
    let mut metrics_facts = Map::new();
    let mut pre_facts = Map::new();
    let mut rec_facts = Map::new();
    let is_prom_live = source == "prometheus-live";
    let cadvisor_end = if is_prom_live { l_end + 60 } else { l_end };

    for metric in METRICS {
        let Some(vals) = service_series
            .get(metric)
            .and_then(|b| b.get("values"))
            .and_then(|v| v.as_array())
        else {
            gaps.insert(format!("service_{metric}_missing"));
            continue;
        };
        let load_pts = slice_series(vals, start, step, l_start, l_end, "load");
        let pre_pts = slice_series(vals, start, step, l_start, l_end, "pre");
        let rec_pts = slice_series(vals, start, step, l_start, l_end, "recovery");
        let mut stat = window_stats(&load_pts);
        if is_prom_live && RESOURCES.contains(&metric) {
            // cAdvisor 30-60s scrape + rate([1m]) lags behind short bursts by up to 60s;
            // include [l_start, l_end + 60] for peak capture without inflating load-window coverage.
            let tail_pts = slice_series(vals, start, step, l_start, cadvisor_end, "load");
            let tail_peak = window_stats(&tail_pts)["peak"].as_f64();
            let combined = [stat["peak"].as_f64(), tail_peak]
                .into_iter()
                .flatten()
                .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));
            if let Some(obj) = stat.as_object_mut() {
                obj.insert("peak".into(), json!(combined));
            }
        }
        let limit_per = if RESOURCES.contains(&metric) {
            limits_per
                .and_then(|m| m.get(metric))
                .and_then(|v| v.as_f64())
        } else {
            None
        };
        let total_limit = limit_per.map(|lp| lp * replica_count as f64);
        let peak_ratio = match (stat["peak"].as_f64(), total_limit) {
            (Some(pk), Some(tl)) if tl > 0.0 => round_f64(Some(pk / tl), 4),
            _ => None,
        };
        stat["total_limit"] = round_val(total_limit, 4);
        stat["peak_ratio_of_limit"] = match peak_ratio {
            Some(v) => json!(v),
            None => Value::Null,
        };
        metrics_facts.insert(metric.into(), stat);
        if !pre_pts.is_empty() {
            pre_facts.insert(metric.into(), window_stats(&pre_pts));
        }
        if !rec_pts.is_empty() {
            rec_facts.insert(metric.into(), window_stats(&rec_pts));
        }
    }

    let resource_expected: Vec<usize> = RESOURCES
        .iter()
        .filter_map(|m| {
            metrics_facts
                .get(*m)
                .and_then(|v| v["expected"].as_u64())
                .map(|n| n as usize)
        })
        .collect();
    let resource_observed: Vec<usize> = RESOURCES
        .iter()
        .filter_map(|m| {
            metrics_facts
                .get(*m)
                .and_then(|v| v["observed"].as_u64())
                .map(|n| n as usize)
        })
        .collect();
    let mut service_valid = true;

    if overlap_start > overlap_end
        || resource_expected.is_empty()
        || resource_expected.iter().copied().max().unwrap_or(0) == 0
    {
        service_valid = false;
        gaps.insert("service_window_mismatch".into());
        add_counterexample(
            counterexamples,
            "SERVICE_WINDOW_MISMATCH",
            "invalidates_bound",
            "service.range",
            json!({"start": start, "end": end}),
            json!({"start": l_start, "end": l_end}),
            i18n::ce_msg("SERVICE_WINDOW_MISMATCH", lang),
        );
    } else {
        let missing_res: Vec<&str> = RESOURCES
            .iter()
            .copied()
            .filter(|m| !metrics_facts.contains_key(*m))
            .collect();
        let gapped_res: Vec<&str> = RESOURCES
            .iter()
            .copied()
            .filter(|m| {
                metrics_facts.get(*m).is_some_and(|v| {
                    v["observed"].as_u64().unwrap_or(0) < v["expected"].as_u64().unwrap_or(0)
                })
            })
            .collect();
        if !missing_res.is_empty() || !gapped_res.is_empty() {
            service_valid = false;
            gaps.insert("service_metrics_gap".into());
            add_counterexample(
                counterexamples,
                "SERVICE_METRICS_GAP",
                "invalidates_bound",
                "service.resources",
                json!({"missing": missing_res, "gapped": gapped_res}),
                json!("complete resource points in load window"),
                i18n::ce_msg("SERVICE_METRICS_GAP", lang),
            );
        }
        let min_obs = resource_observed.iter().copied().min().unwrap_or(0);
        let min_exp = resource_expected.iter().copied().min().unwrap_or(0);
        let configured_min_pts = criteria["min_service_points"].as_u64().unwrap_or(5) as usize;
        let load_span_s = (l_end - l_start).max(0);
        let min_pts = if step <= 15
            && load_span_s >= 30
            && min_exp >= 3
            && min_obs >= min_exp
            && configured_min_pts == 5
        {
            min_exp
        } else {
            configured_min_pts
        };
        if min_obs < min_pts {
            service_valid = false;
            gaps.insert("service_coarse_sampling".into());
            add_counterexample(
                counterexamples,
                "SERVICE_COARSE_SAMPLING",
                "invalidates_bound",
                "service.observed_points",
                json!(min_obs),
                json!(min_pts),
                i18n::ce_coarse_sampling_msg(min_obs, step, lang),
            );
        }
    }

    // Recovery window
    let mut recovery_details: Vec<String> = Vec::new();
    let rec_all_empty = rec_facts.is_empty()
        || rec_facts
            .values()
            .all(|v| v["observed"].as_u64().unwrap_or(0) == 0);
    let recovery_summary = if rec_all_empty {
        gaps.insert("recovery_window_unobserved".into());
        add_counterexample(
            counterexamples,
            "NO_RECOVERY_OBSERVED",
            "limits_conclusion",
            "service.recovery",
            json!(0),
            json!(">= 1 post-load sample"),
            i18n::ce_msg("NO_RECOVERY_UNOBSERVED", lang),
        );
        json!({
            "observed": false,
            "recovered": Value::Null,
            "metrics": rec_facts,
            "details": recovery_details,
        })
    } else {
        let mut recovered = true;
        if let Some(last_b) = rec_facts.get("backlog").and_then(|v| v["last"].as_f64()) {
            if last_b > 0.0 {
                recovered = false;
                recovery_details.push(i18n::recovery_backlog_detail(last_b, lang));
            }
        }
        let cpu_load = metrics_facts.get("cpu").and_then(|v| v["peak"].as_f64());
        let cpu_rec = rec_facts.get("cpu").and_then(|v| v["last"].as_f64());
        let cpu_pre = pre_facts.get("cpu").and_then(|v| v["mean"].as_f64());
        if let (Some(cl), Some(cr)) = (cpu_load, cpu_rec) {
            if cl > 0.0 && cr >= cl * 0.9 && cpu_pre.map_or(true, |cp| cr > cp * 1.25) {
                recovered = false;
                recovery_details.push(i18n::recovery_cpu_detail(lang));
            }
        }
        if !recovered {
            gaps.insert("recovery_incomplete".into());
            add_counterexample(
                counterexamples,
                "NO_RECOVERY_OBSERVED",
                "limits_conclusion",
                "service.recovery",
                json!(recovery_details),
                json!("post-load drop to baseline"),
                i18n::ce_msg("NO_RECOVERY_INCOMPLETE", lang),
            );
        }
        json!({
            "observed": true,
            "recovered": recovered,
            "metrics": rec_facts,
            "details": recovery_details,
        })
    };

    let mut restarts = Value::Null;
    let mut oom_detected = false;
    if let Some(dep) = sdoc.get("deployment").and_then(|v| v.as_object()) {
        if let Some(counts) = dep.get("restarts").and_then(|v| v.as_array()) {
            if counts.iter().all(|v| v.is_i64()) {
                let sum: i64 = counts.iter().filter_map(|v| v.as_i64()).sum();
                restarts = json!(sum);
            }
        }
        if let Some(ooms) = dep.get("last_oom").and_then(|v| v.as_array()) {
            oom_detected = ooms.iter().any(|v| v.as_bool().unwrap_or(false));
        }
    }

    let service_facts = json!({
        "status": if service_valid { "aligned" } else { "incomplete" },
        "source": source,
        "range": rng,
        "replica_count": replica_count,
        "metrics": metrics_facts,
        "pre_window": pre_facts,
        "restarts": restarts,
        "oom_detected": oom_detected,
        "diagnostics": analyze_service_diagnostics(sdoc.get("diagnostics"), start, step, l_start, cadvisor_end),
    });
    (service_facts, recovery_summary, service_valid)
}

fn analyze_dependencies(
    deps_doc: Option<&Value>,
    dep_service_docs: &[(&DepServiceSpec, Value)],
    load_start: Option<i64>,
    load_end: Option<i64>,
    gaps: &mut BTreeSet<String>,
    counterexamples: &mut Vec<Value>,
    lang: Lang,
) -> Value {
    if deps_doc.is_none() && dep_service_docs.is_empty() {
        gaps.insert("dependencies_unobserved".into());
        add_counterexample(
            counterexamples,
            "DEPENDENCY_UNOBSERVED",
            "limits_conclusion",
            "dependencies",
            Value::Null,
            json!("optional sanitized dependency series"),
            i18n::ce_msg("DEPENDENCY_UNOBSERVED", lang),
        );
        return json!({"status": "unobserved", "items": []});
    }

    let mut items_out = Vec::new();
    let mut mock_names = Vec::new();
    let mut range_out = Value::Null;

    if let Some(ddoc) = deps_doc {
        let rng = &ddoc["range"];
        range_out = rng.clone();
        let start = rng["start"].as_i64().unwrap();
        let step = rng["step_seconds"].as_i64().unwrap();

        for dep in ddoc["dependencies"].as_array().unwrap() {
            let name = dep["name"].as_str().unwrap();
            let kind = dep["kind"].as_str().unwrap();
            let mode = dep["mode"].as_str().unwrap();
            if mode == "mock" {
                mock_names.push(name.to_string());
            }
            let mut dep_metrics = Map::new();
            let mut dep_pre = Map::new();
            for (metric, vals_val) in dep["series"].as_object().unwrap() {
                let vals = vals_val.as_array().unwrap();
                let (Some(ls), Some(le)) = (load_start, load_end) else {
                    dep_metrics.insert(
                        metric.clone(),
                        json!({"expected": 0, "observed": 0, "peak": Value::Null, "mean": Value::Null}),
                    );
                    continue;
                };
                let load_pts = slice_series(vals, start, step, ls, le, "load");
                let pre_pts = slice_series(vals, start, step, ls, le, "pre");
                let st = window_stats(&load_pts);
                if st["observed"].as_u64().unwrap_or(0) < st["expected"].as_u64().unwrap_or(0) {
                    gaps.insert(format!("dependency_{name}_{metric}_gap"));
                }
                dep_metrics.insert(metric.clone(), st);
                if !pre_pts.is_empty() {
                    dep_pre.insert(metric.clone(), window_stats(&pre_pts));
                }
            }
            items_out.push(json!({
                "name": name,
                "kind": kind,
                "mode": mode,
                "metrics": dep_metrics,
                "pre_window": dep_pre,
            }));
        }
    }

    for (spec, sdoc) in dep_service_docs {
        let rng = sdoc.get("range").filter(|v| v.is_object());
        let Some(rng) = rng else {
            gaps.insert(format!("dependency_{}_snapshot_only", spec.name));
            continue;
        };
        if range_out.is_null() {
            range_out = rng.clone();
        }
        let start = rng["start"].as_i64().unwrap_or(0);
        let step = rng["step_seconds"].as_i64().unwrap_or(10).max(1);
        let replicas = sdoc
            .get("replicas")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(1)
            .max(1) as f64;
        let limits = sdoc.get("limits_per_replica").and_then(|v| v.as_object());
        let cpu_lim = limits
            .and_then(|l| l.get("cpu"))
            .and_then(|v| v.as_f64())
            .map(|v| v * replicas);
        let mem_lim = limits
            .and_then(|l| l.get("memory"))
            .and_then(|v| v.as_f64())
            .map(|v| v * replicas);

        let mut dep_metrics = Map::new();
        let mut dep_pre = Map::new();
        let mut cpu_ratio_peak: Option<f64> = None;
        let mut mem_ratio_peak: Option<f64> = None;

        if let (Some(ls), Some(le)) = (load_start, load_end) {
            let is_prom_live =
                sdoc.get("source").and_then(|v| v.as_str()) == Some("prometheus-live");
            let cadvisor_end = if is_prom_live { le + 60 } else { le };
            if let Some(svc) = sdoc.get("service").and_then(|v| v.as_object()) {
                for (m, tot_lim) in [("cpu", cpu_lim), ("memory", mem_lim)] {
                    if let Some(vals) = svc
                        .get(m)
                        .and_then(|b| b.get("values"))
                        .and_then(|v| v.as_array())
                    {
                        let load_pts = slice_series(vals, start, step, ls, le, "load");
                        let pre_pts = slice_series(vals, start, step, ls, le, "pre");
                        let mut st = window_stats(&load_pts);
                        if is_prom_live {
                            let tail_pts =
                                slice_series(vals, start, step, ls, cadvisor_end, "load");
                            let tail_peak = window_stats(&tail_pts)["peak"].as_f64();
                            let combined = [st["peak"].as_f64(), tail_peak]
                                .into_iter()
                                .flatten()
                                .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |mx| mx.max(x))));
                            if let Some(obj) = st.as_object_mut() {
                                obj.insert("peak".into(), json!(combined));
                            }
                        }
                        let ratio = match (st["peak"].as_f64(), tot_lim) {
                            (Some(p), Some(lim)) if lim > 0.0 => round_f64(Some(p / lim), 4),
                            _ => None,
                        };
                        if m == "cpu" {
                            cpu_ratio_peak = ratio;
                        } else {
                            mem_ratio_peak = ratio;
                        }
                        if let Some(obj) = st.as_object_mut() {
                            obj.insert("total_limit".into(), json!(tot_lim));
                            obj.insert("peak_ratio_of_limit".into(), json!(ratio));
                        }
                        dep_metrics.insert(m.into(), st);
                        if !pre_pts.is_empty() {
                            dep_pre.insert(m.into(), window_stats(&pre_pts));
                        }
                    }
                }
            }
            let ddiag =
                analyze_service_diagnostics(sdoc.get("diagnostics"), start, step, ls, cadvisor_end);
            let thr_peak = ddiag.get("cpu_throttling_peak").and_then(|v| v.as_f64());
            let restarts_delta = ddiag.get("restarts_delta").and_then(|v| v.as_f64());
            let host_iowait_peak = ddiag.get("host_node_iowait_peak").and_then(|v| v.as_f64());
            if let Some(tp) = thr_peak {
                dep_metrics.insert("cpu_throttling".into(), json!({"peak": tp}));
            }
            if let Some(rd) = restarts_delta {
                dep_metrics.insert("restarts_delta".into(), json!(rd));
            }
            if let Some(io) = host_iowait_peak {
                dep_metrics.insert("host_iowait".into(), json!({"peak": io}));
            }
            if let Some(dbe) = ddiag.get("db_engine").filter(|v| v.is_object()) {
                dep_metrics.insert("db_engine".into(), dbe.clone());
            }
            if let Some(ce) = ddiag.get("cache_engine").filter(|v| v.is_object()) {
                dep_metrics.insert("cache_engine".into(), ce.clone());
            }
            if let Some(mq) = ddiag.get("mq_engine").filter(|v| v.is_object()) {
                dep_metrics.insert("mq_engine".into(), mq.clone());
            }
            if let Some(mws) = ddiag
                .get("middleware_engines")
                .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()))
            {
                dep_metrics.insert("middleware_engines".into(), mws.clone());
            }
            if let Some(gws) = ddiag
                .get("gateway_engines")
                .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()))
            {
                dep_metrics.insert("gateway_engines".into(), gws.clone());
            }
            let sat = [cpu_ratio_peak, mem_ratio_peak, thr_peak]
                .into_iter()
                .flatten()
                .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));
            if let Some(sv) = sat {
                dep_metrics.insert("saturation".into(), json!({"peak": sv}));
            }
        }

        if spec.mode == "mock" {
            mock_names.push(spec.name.clone());
        }
        items_out.push(json!({
            "name": spec.name,
            "kind": spec.kind,
            "mode": spec.mode,
            "source": sdoc.get("source").cloned().unwrap_or(Value::Null),
            "replica_count": replicas as i64,
            "metrics": dep_metrics,
            "pre_window": dep_pre,
        }));
    }

    if !mock_names.is_empty() {
        gaps.insert("dependency_mocked".into());
        add_counterexample(
            counterexamples,
            "DEPENDENCY_MOCKED",
            "limits_conclusion",
            "dependencies.mode",
            json!(mock_names),
            json!("real"),
            i18n::ce_msg("DEPENDENCY_MOCKED", lang),
        );
    }
    json!({"status": "observed", "range": range_out, "items": items_out})
}

fn pct_ms(vals: &[f64], pct: f64) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    let mut ordered = vals.to_vec();
    ordered.sort_by(|a, b| a.total_cmp(b));
    let idx = ((ordered.len() as f64 * pct).ceil() as usize).saturating_sub(1);
    round_f64(Some(ordered[idx.min(ordered.len() - 1)]), 3)
}

fn fmt_pct(val: Option<f64>, lang: Lang) -> String {
    match val {
        None => i18n::na_label(lang).into(),
        Some(v) => format!("{:.1}%", v * 100.0),
    }
}

fn fmt_ms(val: Option<f64>, lang: Lang) -> String {
    match val {
        None => i18n::na_label(lang).into(),
        Some(v) => format!("{v:.1}ms"),
    }
}

fn fmt_cnt(val: Option<f64>, lang: Lang) -> String {
    match val {
        None => i18n::na_label(lang).into(),
        Some(v) if (v - v.round()).abs() < 1e-9 => format!("{}", v.round() as i64),
        Some(v) => format!("{v:.1}"),
    }
}

fn fmt_opt_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn diagnose_run(
    execution_path: &Path,
    service_path: Option<&Path>,
    dependencies_path: Option<&Path>,
    criteria_path: Option<&Path>,
) -> Result<Value> {
    diagnose_run_with_lang(
        execution_path,
        service_path,
        dependencies_path,
        criteria_path,
        Lang::En,
    )
}

pub fn diagnose_run_with_lang(
    execution_path: &Path,
    service_path: Option<&Path>,
    dependencies_path: Option<&Path>,
    criteria_path: Option<&Path>,
    lang: Lang,
) -> Result<Value> {
    diagnose_run_with_traces_and_lang(
        execution_path,
        service_path,
        dependencies_path,
        criteria_path,
        None,
        lang,
    )
}

pub struct DiagnoseOptions<'a> {
    pub service_path: Option<&'a Path>,
    pub dependencies_path: Option<&'a Path>,
    pub dep_services: &'a [DepServiceSpec],
    pub criteria_path: Option<&'a Path>,
    pub traces_path: Option<&'a Path>,
    pub profile_path: Option<&'a Path>,
    pub runtime_params: &'a BTreeMap<String, String>,
    pub lang: Lang,
}

pub fn diagnose_run_with_traces_and_lang(
    execution_path: &Path,
    service_path: Option<&Path>,
    dependencies_path: Option<&Path>,
    criteria_path: Option<&Path>,
    traces_path: Option<&Path>,
    lang: Lang,
) -> Result<Value> {
    let empty_params = BTreeMap::new();
    let opts = DiagnoseOptions {
        service_path,
        dependencies_path,
        dep_services: &[],
        criteria_path,
        traces_path,
        profile_path: None,
        runtime_params: &empty_params,
        lang,
    };
    diagnose_run_with_options(execution_path, &opts)
}

pub fn diagnose_run_with_options(
    execution_path: &Path,
    opts: &DiagnoseOptions<'_>,
) -> Result<Value> {
    let service_path = opts.service_path;
    let dependencies_path = opts.dependencies_path;
    let criteria_path = opts.criteria_path;
    let traces_path = opts.traces_path;
    let profile_path = opts.profile_path;
    let lang = opts.lang;

    let profile_doc: Option<Value> = match profile_path {
        Some(p) => Some(
            crate::profiling::parse_offline_profile(p, 15)
                .map_err(|e| DiagnosisInputError(e.to_string()))?,
        ),
        None => None,
    };
    let profile_summary = crate::profiling::summarize_profile_doc(profile_doc.as_ref());

    let criteria = load_criteria(criteria_path)?;
    let (execution, metrics_doc) = validate_execution(execution_path)?;
    let mut merged_runtime_params: BTreeMap<String, String> = BTreeMap::new();
    if let Some(obj) = execution.get("runtime_params").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            let val_s = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => continue,
            };
            if let Ok((vk, vv)) = crate::engine::validate_runtime_param(&format!("{k}={val_s}")) {
                merged_runtime_params.insert(vk, vv);
            }
        }
    }
    for (k, v) in opts.runtime_params {
        let (vk, vv) = crate::engine::validate_runtime_param(&format!("{k}={v}"))
            .map_err(DiagnosisInputError)?;
        merged_runtime_params.insert(vk, vv);
    }
    let service_doc = match service_path {
        Some(p) => Some(validate_service(p, Some(&execution["target"]))?),
        None => None,
    };
    let deps_doc = match dependencies_path {
        Some(p) => Some(load_dependencies(p)?),
        None => None,
    };
    let mut dep_service_docs: Vec<(&DepServiceSpec, Value)> =
        Vec::with_capacity(opts.dep_services.len());
    for spec in opts.dep_services {
        let sdoc = validate_service(&spec.path, None)?;
        dep_service_docs.push((spec, sdoc));
    }
    let traces_doc = match traces_path {
        Some(p) => {
            let td = crate::tracing::load_traces_optional(p)
                .map_err(|e| DiagnosisInputError(e.to_string()))?;
            if !execution["run"].is_null() && !td["run"].is_null() && td["run"] != execution["run"]
            {
                return fail("traces run id does not match execution");
            }
            Some(td)
        }
        None => None,
    };

    let load = &execution["load"];
    let planned_ips = load["iterations_per_second"].as_i64().unwrap();
    let reqs_per_iter = load["requests_per_iteration"].as_i64().unwrap();
    let planned_rps = planned_ips * reqs_per_iter;
    let planned_duration = load["duration_seconds"].as_i64().unwrap();
    let planned_iterations = load["iterations"].as_i64().unwrap();
    let planned_requests = load["request_count"].as_i64().unwrap();
    let max_concurrency = load["max_concurrency"].as_i64().unwrap();

    let mut gaps = BTreeSet::new();
    let mut counterexamples = Vec::new();
    let mut hypotheses = Vec::new();
    let mut retest_plan = Vec::new();

    let window = execution.get("window").and_then(|v| v.as_object());
    let load_start = window
        .and_then(|w| w.get("started_unix"))
        .and_then(|v| v.as_i64());
    let load_end = window
        .and_then(|w| w.get("ended_unix"))
        .and_then(|v| v.as_i64());
    let actual_duration = match (window, load_start, load_end) {
        (Some(w), Some(s), Some(e)) => w
            .get("actual_duration_seconds")
            .and_then(|v| v.as_f64())
            .or(Some((e - s) as f64)),
        _ => None,
    };

    let exec_status = execution["status"].as_str().unwrap_or("");
    let has_exec_timeseries = exec_status != "dry-run" && window.is_some() && metrics_doc.is_some();
    if !has_exec_timeseries {
        gaps.insert("execution_timeseries_missing".into());
        add_counterexample(
            &mut counterexamples,
            "EXECUTION_TIMESERIES_MISSING",
            "invalidates_bound",
            "execution.metrics_file",
            execution
                .get("metrics_file")
                .cloned()
                .unwrap_or(Value::Null),
            json!("metrics.json"),
            i18n::ce_msg("EXECUTION_TIMESERIES_MISSING", lang),
        );
    }

    let empty_vec = Vec::new();
    let buckets = metrics_doc
        .as_ref()
        .and_then(|m| m["buckets"].as_array())
        .unwrap_or(&empty_vec);
    let summary = execution.get("summary").and_then(|v| v.as_object());

    let (
        actual_requests,
        completed_iterations,
        dropped_iterations,
        http_failed,
        biz_ok_reqs,
        biz_fail_reqs,
        biz_ok_iters,
        biz_fail_iters,
        peak_vus,
        latency_ms,
        timing_breakdown,
        by_step,
    ) = if let Some(sum) = summary {
        let lat = validate_latency_dict(
            sum.get("latency_ms").unwrap_or(&json!({"observed": 0})),
            "execution.summary.latency_ms",
        )?;
        let tb = match sum.get("timing_breakdown_ms").and_then(|v| v.as_object()) {
            Some(obj) => {
                let mut m = Map::new();
                for (phase, val) in obj {
                    if val.is_object() {
                        m.insert(
                            phase.clone(),
                            validate_latency_dict(val, &format!("timing_breakdown_ms.{phase}"))?,
                        );
                    }
                }
                Some(Value::Object(m))
            }
            None => None,
        };
        let mut steps_out = Vec::new();
        if let Some(arr) = sum.get("by_step").and_then(|v| v.as_array()) {
            for (idx, item) in arr.iter().enumerate() {
                let Some(so) = item.as_object() else { continue };
                let Some(name) = so.get("name").and_then(|v| v.as_str()) else {
                    continue;
                };
                let st_lat = validate_latency_dict(
                    so.get("latency_ms").unwrap_or(&json!({"observed": 0})),
                    &format!("execution.summary.by_step[{idx}].latency_ms"),
                )?;
                let st_ttfb = match so.get("ttfb_ms").filter(|v| v.is_object()) {
                    Some(v) => validate_latency_dict(
                        v,
                        &format!("execution.summary.by_step[{idx}].ttfb_ms"),
                    )?,
                    None => {
                        json!({"observed": 0, "p50": Value::Null, "p95": Value::Null, "p99": Value::Null, "max": Value::Null})
                    }
                };
                steps_out.push(json!({
                    "name": name,
                    "requests": so.get("requests").and_then(|v| v.as_i64()).unwrap_or(0),
                    "request_share": so.get("request_share").cloned().unwrap_or(Value::Null),
                    "http_failed": so.get("http_failed").and_then(|v| v.as_i64()).unwrap_or(0),
                    "http_error_rate": so.get("http_error_rate").cloned().unwrap_or(Value::Null),
                    "business_ok_requests": so.get("business_ok_requests").and_then(|v| v.as_i64()).unwrap_or(0),
                    "business_failed_requests": so.get("business_failed_requests").and_then(|v| v.as_i64()).unwrap_or(0),
                    "business_request_success_rate": so.get("business_request_success_rate").cloned().unwrap_or(Value::Null),
                    "latency_ms": st_lat,
                    "ttfb_ms": st_ttfb,
                }));
            }
        }
        (
            sum.get("actual_requests")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            sum.get("completed_iterations")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            sum.get("dropped_iterations")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            sum.get("http_failed_requests")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            sum.get("business_ok_requests")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            sum.get("business_failed_requests")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            sum.get("business_ok_iterations")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            sum.get("business_failed_iterations")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            sum.get("peak_vus").and_then(|v| v.as_i64()),
            lat,
            tb,
            steps_out,
        )
    } else {
        let mut reqs = 0;
        let mut iters = 0;
        let mut dropped = 0;
        let mut hf = 0;
        let mut bok_r = 0;
        let mut bfl_r = 0;
        let mut bok_i = 0;
        let mut bfl_i = 0;
        let mut p_vus: Option<i64> = None;
        let mut obs_lat = 0;
        let mut p95_max: Option<f64> = None;
        let mut max_max: Option<f64> = None;
        for b in buckets {
            reqs += b["requests"].as_i64().unwrap_or(0);
            iters += b["iterations"].as_i64().unwrap_or(0);
            dropped += b["dropped_iterations"].as_i64().unwrap_or(0);
            hf += b["http_failed"].as_i64().unwrap_or(0);
            bok_r += b["business_ok_requests"].as_i64().unwrap_or(0);
            bfl_r += b["business_failed_requests"].as_i64().unwrap_or(0);
            bok_i += b["business_ok_iterations"].as_i64().unwrap_or(0);
            bfl_i += b["business_failed_iterations"].as_i64().unwrap_or(0);
            if let Some(v) = b["peak_vus"].as_i64() {
                p_vus = Some(p_vus.map_or(v, |m| m.max(v)));
            }
            obs_lat += b["latency_ms"]["observed"].as_i64().unwrap_or(0);
            if let Some(v) = b["latency_ms"]["p95"].as_f64() {
                p95_max = Some(p95_max.map_or(v, |m| m.max(v)));
            }
            if let Some(v) = b["latency_ms"]["max"].as_f64() {
                max_max = Some(max_max.map_or(v, |m| m.max(v)));
            }
        }
        (
            reqs,
            iters,
            dropped,
            hf,
            bok_r,
            bfl_r,
            bok_i,
            bfl_i,
            p_vus,
            json!({
                "observed": obs_lat,
                "p50": Value::Null,
                "p95": p95_max,
                "p99": Value::Null,
                "max": max_max,
            }),
            None,
            Vec::new(),
        )
    };

    // Steady window
    let mut steady_window = json!({
        "valid": false,
        "started_unix": Value::Null,
        "ended_unix": Value::Null,
        "duration_seconds": 0,
    });
    let mut steady_requests: i64 = 0;
    let mut steady_iterations: i64 = 0;
    let mut steady_biz_ok_reqs: i64 = 0;
    let mut steady_rps: Option<f64> = None;
    let mut steady_ips: Option<f64> = None;
    let mut steady_biz_ok_rps: Option<f64> = None;
    let mut arrival_ratio: Option<f64> = None;
    let mut severe_under_bucket_ratio: Option<f64> = None;

    if has_exec_timeseries {
        if let (Some(ls), Some(le)) = (load_start, load_end) {
            let trim = criteria["steady_trim_seconds"].as_i64().unwrap_or(0);
            let active_start = buckets
                .iter()
                .find(|b| b["requests"].as_i64().unwrap_or(0) > 0)
                .or_else(|| buckets.first())
                .and_then(|b| b["ts"].as_i64())
                .unwrap_or(ls);
            let active_end = buckets
                .iter()
                .rev()
                .find(|b| b["requests"].as_i64().unwrap_or(0) > 0)
                .or_else(|| buckets.last())
                .and_then(|b| b["ts"].as_i64())
                .map(|t| t + 1)
                .unwrap_or(le);
            let s_start = active_start + trim;
            let s_end = active_end - trim;
            let s_dur = (s_end - s_start).max(0);
            steady_window["started_unix"] = json!(s_start);
            steady_window["ended_unix"] = json!(s_end);
            steady_window["started_at"] = utc_iso(Some(s_start));
            steady_window["ended_at"] = utc_iso(Some(s_end));
            steady_window["duration_seconds"] = json!(s_dur);

            let min_steady = criteria["min_steady_seconds"].as_i64().unwrap_or(10);
            if s_dur >= min_steady && !matches!(exec_status, "dry-run" | "timeout") {
                steady_window["valid"] = json!(true);
                let mut by_ts: HashMap<i64, i64> = HashMap::new();
                for b in buckets {
                    let ts = b["ts"].as_i64().unwrap();
                    by_ts.insert(ts, b["requests"].as_i64().unwrap_or(0));
                    if ts >= s_start && ts < s_end {
                        steady_requests += b["requests"].as_i64().unwrap_or(0);
                        steady_iterations += b["iterations"].as_i64().unwrap_or(0);
                        steady_biz_ok_reqs += b["business_ok_requests"].as_i64().unwrap_or(0);
                    }
                }
                let s_dur_f = s_dur as f64;
                let eff_dur = if trim == 0 {
                    actual_duration
                        .filter(|&d| d > 0.0)
                        .map(|d| d.min(s_dur_f))
                        .unwrap_or(s_dur_f)
                } else {
                    s_dur_f
                };
                steady_rps = Some(steady_requests as f64 / eff_dur);
                steady_ips = Some(steady_iterations as f64 / eff_dur);
                steady_biz_ok_rps = Some(steady_biz_ok_reqs as f64 / eff_dur);
                arrival_ratio = Some(steady_rps.unwrap() / planned_rps as f64);
                let severe_floor = planned_rps as f64 * 0.8;
                let (check_start, check_end) =
                    if trim == 0 && s_dur >= 4 && s_dur_f > eff_dur + 0.25 {
                        (s_start + 1, s_end - 1)
                    } else {
                        (s_start, s_end)
                    };
                let check_span = (check_end - check_start).max(1) as f64;
                let under_count = (check_start..check_end)
                    .filter(|ts| (*by_ts.get(ts).unwrap_or(&0) as f64) < severe_floor)
                    .count();
                severe_under_bucket_ratio = Some(under_count as f64 / check_span);
            } else {
                gaps.insert("no_steady_window".into());
                add_counterexample(
                    &mut counterexamples,
                    "NO_STEADY_WINDOW",
                    "invalidates_bound",
                    "steady_window.duration_seconds",
                    json!(s_dur),
                    json!(min_steady),
                    i18n::ce_msg("NO_STEADY_WINDOW", lang),
                );
            }
        }
    }

    // Generator headroom
    let default_hr = json!({"source": "unavailable", "samples": []});
    let headroom_doc = metrics_doc
        .as_ref()
        .map(|m| &m["generator_headroom"])
        .unwrap_or(&default_hr);
    let hr_source = headroom_doc["source"].as_str().unwrap_or("unavailable");
    let hr_samples = headroom_doc["samples"].as_array().unwrap_or(&empty_vec);
    let gen_cpu_peak = hr_samples
        .iter()
        .filter_map(|s| s["cpu_ratio"].as_f64())
        .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));
    let gen_mem_peak = hr_samples
        .iter()
        .filter_map(|s| s["memory_ratio"].as_f64())
        .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));
    if hr_samples.is_empty() {
        gaps.insert("generator_headroom_missing".into());
    }

    let dropped_ratio = if planned_iterations > 0 {
        dropped_iterations as f64 / planned_iterations as f64
    } else {
        0.0
    };
    let vu_utilization = peak_vus.map(|pv| pv as f64 / max_concurrency as f64);
    let http_error_rate = if actual_requests > 0 {
        Some(http_failed as f64 / actual_requests as f64)
    } else {
        None
    };
    let http_success_rate = if actual_requests > 0 {
        Some((actual_requests - http_failed) as f64 / actual_requests as f64)
    } else {
        None
    };
    let biz_req_total = biz_ok_reqs + biz_fail_reqs;
    let biz_iter_total = biz_ok_iters + biz_fail_iters;
    let biz_req_rate = if biz_req_total > 0 {
        Some(biz_ok_reqs as f64 / biz_req_total as f64)
    } else {
        None
    };
    let biz_iter_rate = if biz_iter_total > 0 {
        Some(biz_ok_iters as f64 / biz_iter_total as f64)
    } else {
        None
    };

    // Service & dependency alignment
    let (service_facts, recovery_facts, service_valid) = analyze_service(
        service_doc.as_ref(),
        load_start,
        load_end,
        &criteria,
        &mut gaps,
        &mut counterexamples,
        lang,
    );
    let deps_facts = analyze_dependencies(
        deps_doc.as_ref(),
        &dep_service_docs,
        load_start,
        load_end,
        &mut gaps,
        &mut counterexamples,
        lang,
    );

    let reason = execution.get("reason").and_then(|v| v.as_str());
    let early_non_breach_stop = exec_status != "passed"
        && (reason.is_some_and(|r| NON_BREACH_STOPS.contains(&r))
            || matches!(exec_status, "timeout" | "dry-run"));
    if exec_status != "passed" && reason != Some("process_exit") {
        add_counterexample(
            &mut counterexamples,
            "EARLY_STOP",
            if early_non_breach_stop {
                "invalidates_bound"
            } else {
                "limits_conclusion"
            },
            "execution.reason",
            execution.get("reason").cloned().unwrap_or(Value::Null),
            json!("process_exit"),
            i18n::ce_early_stop_msg(exec_status, reason.unwrap_or("None"), lang),
        );
    }

    let mut generator_saturated = false;
    let is_coarse_loadavg = hr_source == "posix-loadavg";
    let max_gen_cpu = criteria["max_generator_cpu_ratio"].as_f64().unwrap();
    let max_gen_mem = criteria["max_generator_memory_ratio"].as_f64().unwrap();
    if let Some(gcp) = gen_cpu_peak {
        if gcp >= max_gen_cpu {
            if is_coarse_loadavg {
                add_counterexample(
                    &mut counterexamples,
                    "GENERATOR_SATURATED",
                    "limits_conclusion",
                    "generator.cpu_ratio",
                    round_val(Some(gcp), 4),
                    json!(max_gen_cpu),
                    i18n::ce_msg("GENERATOR_SATURATED_COARSE", lang),
                );
            } else {
                generator_saturated = true;
                add_counterexample(
                    &mut counterexamples,
                    "GENERATOR_SATURATED",
                    "invalidates_bound",
                    "generator.cpu_ratio",
                    round_val(Some(gcp), 4),
                    json!(max_gen_cpu),
                    i18n::ce_msg("GENERATOR_SATURATED_CPU", lang),
                );
            }
        }
    }
    if let Some(gmp) = gen_mem_peak {
        if gmp >= max_gen_mem {
            generator_saturated = true;
            add_counterexample(
                &mut counterexamples,
                "GENERATOR_SATURATED",
                "invalidates_bound",
                "generator.memory_ratio",
                round_val(Some(gmp), 4),
                json!(max_gen_mem),
                i18n::ce_msg("GENERATOR_SATURATED_MEM", lang),
            );
        }
    }

    let max_dropped_ratio = criteria["max_dropped_iteration_ratio"].as_f64().unwrap();
    let min_arrival_ratio = criteria["min_arrival_ratio"].as_f64().unwrap();
    let mut concurrency_capped = false;
    if has_exec_timeseries
        && vu_utilization.is_some_and(|u| u >= 1.0)
        && (dropped_ratio > max_dropped_ratio
            || arrival_ratio.is_some_and(|r| r < min_arrival_ratio))
    {
        concurrency_capped = true;
        add_counterexample(
            &mut counterexamples,
            "CONCURRENCY_CAPPED",
            "invalidates_bound",
            "arrival.peak_vus",
            json!({
                "peak_vus": peak_vus,
                "max_concurrency": max_concurrency,
                "dropped": dropped_iterations,
            }),
            json!({"max_dropped_iteration_ratio": max_dropped_ratio}),
            i18n::ce_msg("CONCURRENCY_CAPPED", lang),
        );
    }

    let steady_valid = steady_window["valid"].as_bool().unwrap_or(false);
    let mut arrival_shortfall = false;
    if steady_valid && arrival_ratio.is_some_and(|r| r < min_arrival_ratio) {
        arrival_shortfall = true;
        add_counterexample(
            &mut counterexamples,
            "ARRIVAL_RATE_SHORTFALL",
            "invalidates_bound",
            "arrival.arrival_ratio",
            round_val(arrival_ratio, 4),
            json!(min_arrival_ratio),
            i18n::ce_msg("ARRIVAL_RATE_SHORTFALL_RATIO", lang),
        );
    } else if dropped_ratio > max_dropped_ratio && has_exec_timeseries {
        arrival_shortfall = true;
        add_counterexample(
            &mut counterexamples,
            "ARRIVAL_RATE_SHORTFALL",
            "invalidates_bound",
            "arrival.dropped_iteration_ratio",
            round_val(Some(dropped_ratio), 4),
            json!(max_dropped_ratio),
            i18n::ce_msg("ARRIVAL_RATE_SHORTFALL_DROPPED", lang),
        );
    }

    let mut arrival_unstable = false;
    if steady_valid && !arrival_shortfall && severe_under_bucket_ratio.is_some_and(|r| r > 0.2) {
        arrival_unstable = true;
        add_counterexample(
            &mut counterexamples,
            "ARRIVAL_RATE_UNSTABLE",
            "invalidates_bound",
            "arrival.severe_under_bucket_ratio",
            round_val(severe_under_bucket_ratio, 4),
            json!(0.2),
            i18n::ce_msg("ARRIVAL_RATE_UNSTABLE", lang),
        );
    }

    // L2 / L3 analysis
    let exec_level = execution
        .get("level")
        .and_then(|v| v.as_str())
        .unwrap_or("L1");
    let is_l2 = matches!(exec_level, "L2" | "L3")
        || execution.get("l2_lifecycle").is_some_and(|v| v.is_object());
    let is_l3 = exec_level == "L3" || execution.get("l3_chain").is_some_and(|v| v.is_object());

    let mut write_lifecycle: Option<Value> = None;
    let mut chain_analysis: Option<Value> = None;
    let mut misrouting_failed = false;
    let mut late_cb_failed = false;
    let mut trace_unavailable = false;
    let mut terminal_breached = false;
    let mut drain_incomplete = false;
    let mut cleanup_failed = false;
    let mut residue_detected = false;
    let mut l2_mock_domains: Vec<String> = Vec::new();
    let mut l3_mock_services: Vec<String> = Vec::new();
    let mut l3_env_diffs: Vec<String> = Vec::new();

    let min_biz_rate = criteria["min_business_success_rate"].as_f64().unwrap();

    if is_l2 {
        let empty_obj = json!({});
        let raw_lc = execution
            .get("l2_lifecycle")
            .filter(|v| v.is_object())
            .unwrap_or(&empty_obj);
        let raw_l2m = summary
            .and_then(|s| s.get("l2_metrics"))
            .filter(|v| v.is_object())
            .unwrap_or(&empty_obj);
        let probe = raw_lc
            .get("misrouting_probe")
            .filter(|v| v.is_object())
            .unwrap_or(&empty_obj);
        let drain = raw_lc
            .get("drain")
            .filter(|v| v.is_object())
            .unwrap_or(&empty_obj);
        let cleanup = raw_lc
            .get("cleanup")
            .filter(|v| v.is_object())
            .unwrap_or(&empty_obj);
        let residue = raw_lc
            .get("residue_check")
            .filter(|v| v.is_object())
            .unwrap_or(&empty_obj);
        let iso_deps_val = raw_lc
            .get("isolation_dependencies")
            .filter(|v| v.is_object())
            .or_else(|| {
                execution
                    .get("isolation")
                    .and_then(|v| v.get("dependencies"))
                    .filter(|v| v.is_object())
            })
            .unwrap_or(&empty_obj);
        let mut iso_sorted = Map::new();
        if let Some(m) = iso_deps_val.as_object() {
            let btree: BTreeMap<&String, &Value> = m.iter().collect();
            for (k, v) in btree {
                iso_sorted.insert(k.clone(), v.clone());
                if v.as_str() == Some("mock") {
                    l2_mock_domains.push(k.clone());
                }
            }
        }
        let sub_rate = raw_l2m.get("submit_success_rate").and_then(|v| v.as_f64());
        let term_rate = raw_l2m
            .get("terminal_success_rate")
            .and_then(|v| v.as_f64());
        let sub_lat = match raw_l2m.get("submit_latency_ms").filter(|v| v.is_object()) {
            Some(v) => validate_latency_dict(v, "l2_metrics.submit_latency_ms")?,
            None => {
                json!({"observed": 0, "p50": Value::Null, "p95": Value::Null, "p99": Value::Null, "max": Value::Null})
            }
        };
        let comp_lat = match raw_l2m
            .get("completion_latency_ms")
            .filter(|v| v.is_object())
        {
            Some(v) => validate_latency_dict(v, "l2_metrics.completion_latency_ms")?,
            None => {
                json!({"observed": 0, "p50": Value::Null, "p95": Value::Null, "p99": Value::Null, "max": Value::Null})
            }
        };

        let mut wl_obj = json!({
            "submit_ok": raw_l2m.get("submit_ok").and_then(|v| v.as_i64()).unwrap_or(0),
            "submit_failed": raw_l2m.get("submit_failed").and_then(|v| v.as_i64()).unwrap_or(0),
            "submit_success_rate": round_val(sub_rate, 4),
            "terminal_ok": raw_l2m.get("terminal_ok").and_then(|v| v.as_i64()).unwrap_or(0),
            "terminal_failed": raw_l2m.get("terminal_failed").and_then(|v| v.as_i64()).unwrap_or(0),
            "terminal_success_rate": round_val(term_rate, 4),
            "submit_latency_ms": sub_lat,
            "completion_latency_ms": comp_lat,
            "misrouting_probe": probe,
            "drain": drain,
            "cleanup": cleanup,
            "residue_check": residue,
            "isolation_dependencies": iso_sorted,
        });
        if let Some(to) = raw_l2m.get("terminal_timed_out").and_then(|v| v.as_i64()) {
            wl_obj["terminal_timed_out"] = json!(to);
        }
        if let Some(af) = raw_l2m.get("async_fairness").filter(|v| v.is_object()) {
            wl_obj["async_fairness"] = af.clone();
        }
        write_lifecycle = Some(wl_obj);

        if reason == Some("misrouting_probe_failed") || probe.get("passed") == Some(&json!(false)) {
            misrouting_failed = true;
            gaps.insert("misrouting_probe_failed".into());
            add_counterexample(
                &mut counterexamples,
                "MISROUTING_PROBE_FAILED",
                "invalidates_bound",
                "l2_lifecycle.misrouting_probe",
                probe.get("status").cloned().unwrap_or(Value::Null),
                probe
                    .get("expected_statuses")
                    .cloned()
                    .unwrap_or(Value::Null),
                i18n::ce_msg("MISROUTING_PROBE_FAILED", lang),
            );
        }
        if reason == Some("terminal_failure_rate") || term_rate.is_some_and(|r| r < min_biz_rate) {
            terminal_breached = true;
            if sub_rate.map_or(true, |r| r >= min_biz_rate) {
                add_counterexample(
                    &mut counterexamples,
                    "SUBMIT_OK_TERMINAL_FAILED",
                    "invalidates_bound",
                    "l2_metrics.terminal_success_rate",
                    round_val(term_rate, 4),
                    json!(min_biz_rate),
                    i18n::ce_msg("SUBMIT_OK_TERMINAL_FAILED", lang),
                );
            }
        }
        if drain.get("drained_cleanly") == Some(&json!(false)) {
            drain_incomplete = true;
            gaps.insert("drain_incomplete".into());
            add_counterexample(
                &mut counterexamples,
                "DRAIN_INCOMPLETE",
                "invalidates_bound",
                "l2_lifecycle.drain.drained_cleanly",
                json!(false),
                json!(true),
                i18n::ce_msg("DRAIN_INCOMPLETE", lang),
            );
        }
        if cleanup
            .get("attempted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            && !cleanup
                .get("passed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        {
            cleanup_failed = true;
            gaps.insert("cleanup_failed".into());
            add_counterexample(
                &mut counterexamples,
                "CLEANUP_FAILED",
                "invalidates_bound",
                "l2_lifecycle.cleanup.status",
                cleanup.get("status").cloned().unwrap_or(Value::Null),
                cleanup
                    .get("expected_statuses")
                    .cloned()
                    .unwrap_or(Value::Null),
                i18n::ce_msg("CLEANUP_FAILED", lang),
            );
        }
        if residue
            .get("attempted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            && !residue
                .get("passed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        {
            residue_detected = true;
            gaps.insert("residue_detected".into());
            add_counterexample(
                &mut counterexamples,
                "RESIDUE_DETECTED",
                "invalidates_bound",
                "l2_lifecycle.residue_check.remaining",
                residue.get("remaining").cloned().unwrap_or(Value::Null),
                json!(0),
                i18n::ce_msg("RESIDUE_DETECTED", lang),
            );
        }
        if !l2_mock_domains.is_empty() {
            gaps.insert("isolation_mock_dependency".into());
            add_counterexample(
                &mut counterexamples,
                "ISOLATED_MOCK_DEPENDENCY",
                "limits_conclusion",
                "isolation.dependencies",
                json!(l2_mock_domains),
                json!("isolated"),
                i18n::ce_iso_mock_msg(&l2_mock_domains.join(", "), lang),
            );
        }
    }

    if is_l3 {
        let empty_obj = json!({});
        let raw_ch = execution
            .get("l3_chain")
            .filter(|v| v.is_object())
            .unwrap_or(&empty_obj);
        let ch_svcs_raw = raw_ch
            .get("services")
            .and_then(|v| v.as_array())
            .or_else(|| {
                execution
                    .get("chain")
                    .and_then(|v| v.get("services"))
                    .and_then(|v| v.as_array())
            });
        let ch_svcs: Vec<Value> = ch_svcs_raw
            .map(|a| {
                a.iter()
                    .filter(|s| s.is_object() && s.get("name").and_then(|v| v.as_str()).is_some())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let svc_meta: HashMap<String, &Value> = ch_svcs
            .iter()
            .filter_map(|s| s["name"].as_str().map(|n| (n.to_string(), s)))
            .collect();
        let diffs_raw = raw_ch
            .get("environment_diffs")
            .and_then(|v| v.as_array())
            .or_else(|| {
                execution
                    .get("chain")
                    .and_then(|v| v.get("environment_diffs"))
                    .and_then(|v| v.as_array())
            });
        if let Some(arr) = diffs_raw {
            for d in arr {
                if let Some(s) = d.as_str() {
                    if !s.trim().is_empty() {
                        l3_env_diffs.push(s.to_string());
                    }
                }
            }
        }
        let late_probe = raw_ch
            .get("late_callback_probe")
            .filter(|v| v.is_object())
            .unwrap_or(&empty_obj);
        let trace_coll = raw_ch
            .get("trace_collection")
            .filter(|v| v.is_object())
            .unwrap_or(&empty_obj);
        let traces: Vec<&Value> = raw_ch
            .get("traces")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter(|t| t.is_object()).collect())
            .unwrap_or_default();

        let mut hop_durations: HashMap<(String, String), Vec<f64>> = HashMap::new();
        let mut hop_errors: HashMap<(String, String), i64> = HashMap::new();
        let mut hop_timeouts: HashMap<(String, String), i64> = HashMap::new();
        let mut hop_backpressure: HashMap<(String, String), i64> = HashMap::new();
        let mut hop_counts: HashMap<(String, String), i64> = HashMap::new();
        let mut total_retries: i64 = 0;
        let mut total_hop_timeouts: i64 = 0;
        let mut total_hop_backpressure: i64 = 0;
        let mut dup_deliveries: i64 = 0;
        let mut late_cb_rejected: i64 = 0;
        let mut marker_missing_rejected: i64 = 0;
        let mut consumer_restarts: i64 = 0;
        let mut completed_traces: i64 = 0;
        let mut failed_traces: i64 = 0;
        let mut e2e_samples: Vec<f64> = Vec::new();

        for tr in &traces {
            let st = tr
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_lowercase();
            if matches!(st.as_str(), "completed" | "ok" | "done") {
                completed_traces += 1;
            } else if matches!(
                st.as_str(),
                "failed" | "error" | "timed_out" | "timeout" | "cancelled"
            ) {
                failed_traces += 1;
            }
            if let Some(t_ms) = tr.get("total_ms").and_then(|v| v.as_f64()) {
                if t_ms >= 0.0 {
                    e2e_samples.push(t_ms);
                }
            }
            total_retries += tr.get("retries").and_then(|v| v.as_i64()).unwrap_or(0);
            dup_deliveries += tr
                .get("duplicate_deliveries")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            late_cb_rejected += tr
                .get("late_callbacks_rejected")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            marker_missing_rejected += tr
                .get("marker_missing_rejected")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            consumer_restarts += tr
                .get("consumer_restarts")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            if let Some(hops) = tr.get("hops").and_then(|v| v.as_array()) {
                for hop in hops {
                    let Some(svc_name) = hop.get("service").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let kind = hop
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or("http")
                        .to_string();
                    let key = (svc_name.to_string(), kind);
                    *hop_counts.entry(key.clone()).or_insert(0) += 1;
                    if let Some(dur) = hop.get("duration_ms").and_then(|v| v.as_f64()) {
                        if dur >= 0.0 {
                            hop_durations.entry(key.clone()).or_default().push(dur);
                        }
                    }
                    let h_st = hop
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("ok")
                        .to_lowercase();
                    if !matches!(h_st.as_str(), "ok" | "completed" | "done" | "success") {
                        *hop_errors.entry(key.clone()).or_insert(0) += 1;
                    }
                    if matches!(
                        h_st.as_str(),
                        "timeout" | "timed_out" | "deadline_exceeded" | "504"
                    ) {
                        *hop_timeouts.entry(key.clone()).or_insert(0) += 1;
                        total_hop_timeouts += 1;
                    }
                    if matches!(
                        h_st.as_str(),
                        "backpressure"
                            | "throttled"
                            | "rate_limited"
                            | "overloaded"
                            | "429"
                            | "503"
                    ) {
                        *hop_backpressure.entry(key).or_insert(0) += 1;
                        total_hop_backpressure += 1;
                    }
                }
            }
        }

        let mut hop_rows: Vec<Value> = Vec::new();
        let mut p95_sum = 0.0;
        for ((svc_name, kind), count) in &hop_counts {
            let durs = hop_durations
                .get(&(svc_name.clone(), kind.clone()))
                .map(|v| v.as_slice())
                .unwrap_or(&[]);
            let p95 = pct_ms(durs, 0.95);
            if let Some(p) = p95 {
                p95_sum += p;
            }
            let max_d = durs
                .iter()
                .copied()
                .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));
            let meta = svc_meta.get(svc_name);
            hop_rows.push(json!({
                "service": svc_name,
                "kind": kind,
                "role": meta.and_then(|m| m.get("role")).and_then(|v| v.as_str()).unwrap_or("service"),
                "mode": meta.and_then(|m| m.get("mode")).and_then(|v| v.as_str()).unwrap_or("real_isolated"),
                "revision": meta.and_then(|m| m.get("revision")).and_then(|v| v.as_str()).unwrap_or("unknown"),
                "observed_hops": count,
                "error_count": hop_errors.get(&(svc_name.clone(), kind.clone())).copied().unwrap_or(0),
                "timeout_count": hop_timeouts.get(&(svc_name.clone(), kind.clone())).copied().unwrap_or(0),
                "backpressure_count": hop_backpressure.get(&(svc_name.clone(), kind.clone())).copied().unwrap_or(0),
                "p50_ms": pct_ms(durs, 0.50),
                "p95_ms": p95,
                "max_ms": round_f64(max_d, 3),
                "share_of_e2e": Value::Null,
            }));
        }
        for row in &mut hop_rows {
            if p95_sum > 0.0 {
                if let Some(p) = row["p95_ms"].as_f64() {
                    row["share_of_e2e"] = round_val(Some(p / p95_sum), 4);
                }
            }
        }
        hop_rows.sort_by(|a, b| {
            let pa = a["p95_ms"].as_f64().unwrap_or(-1.0);
            let pb = b["p95_ms"].as_f64().unwrap_or(-1.0);
            pb.total_cmp(&pa)
                .then_with(|| a["service"].as_str().cmp(&b["service"].as_str()))
        });
        let bottleneck_hop = hop_rows.first().cloned().unwrap_or(Value::Null);
        let e2e_max = e2e_samples
            .iter()
            .copied()
            .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));

        chain_analysis = Some(json!({
            "services": ch_svcs,
            "environment_diffs": l3_env_diffs,
            "late_callback_probe": late_probe,
            "trace_collection": trace_coll,
            "total_traces": traces.len(),
            "completed_traces": completed_traces,
            "failed_traces": failed_traces,
            "e2e_latency_ms": {
                "observed": e2e_samples.len(),
                "p50": pct_ms(&e2e_samples, 0.50),
                "p95": pct_ms(&e2e_samples, 0.95),
                "p99": pct_ms(&e2e_samples, 0.99),
                "max": round_f64(e2e_max, 3),
            },
            "resilience": {
                "total_retries": total_retries,
                "total_hop_timeouts": total_hop_timeouts,
                "total_hop_backpressure": total_hop_backpressure,
                "duplicate_deliveries": dup_deliveries,
                "late_callbacks_rejected": late_cb_rejected,
                "marker_missing_rejected": marker_missing_rejected,
                "consumer_restarts": consumer_restarts,
            },
            "hops": hop_rows,
            "bottleneck_hop": bottleneck_hop,
        }));

        if reason == Some("late_callback_probe_failed")
            || (late_probe
                .get("attempted")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                && late_probe.get("passed") == Some(&json!(false)))
        {
            late_cb_failed = true;
            gaps.insert("late_callback_probe_failed".into());
            add_counterexample(
                &mut counterexamples,
                "LATE_CALLBACK_PROBE_FAILED",
                "invalidates_bound",
                "l3_chain.late_callback_probe",
                late_probe.get("status").cloned().unwrap_or(Value::Null),
                late_probe
                    .get("expected_statuses")
                    .cloned()
                    .unwrap_or(Value::Null),
                i18n::ce_msg("LATE_CALLBACK_PROBE_FAILED", lang),
            );
        }
        if !misrouting_failed
            && !late_cb_failed
            && !trace_coll
                .get("passed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        {
            trace_unavailable = true;
            gaps.insert("chain_trace_unavailable".into());
            add_counterexample(
                &mut counterexamples,
                "CHAIN_TRACE_UNAVAILABLE",
                "invalidates_bound",
                "l3_chain.trace_collection",
                trace_coll
                    .get("trace_count")
                    .cloned()
                    .unwrap_or(Value::Null),
                json!(">= 1 correlated trace"),
                i18n::ce_msg("CHAIN_TRACE_UNAVAILABLE", lang),
            );
        }
        if !traces.is_empty() && (total_retries as f64 / traces.len() as f64) > 0.20 {
            add_counterexample(
                &mut counterexamples,
                "CHAIN_RETRY_AMPLIFICATION",
                if failed_traces > 0 {
                    "invalidates_bound"
                } else {
                    "limits_conclusion"
                },
                "l3_chain.resilience.total_retries",
                json!(total_retries),
                json!(format!("<= 20% of {} traces", traces.len())),
                i18n::ce_chain_retry_msg(traces.len(), total_retries, lang),
            );
        }
        let mut mock_s: Vec<String> = ch_svcs
            .iter()
            .filter(|s| s.get("mode").and_then(|v| v.as_str()) == Some("mock"))
            .filter_map(|s| s.get("name").and_then(|v| v.as_str()).map(String::from))
            .collect();
        mock_s.sort();
        l3_mock_services = mock_s;
        if !l3_mock_services.is_empty() || !l3_env_diffs.is_empty() {
            gaps.insert("chain_mock_or_env_diff".into());
            add_counterexample(
                &mut counterexamples,
                "CHAIN_MOCK_BOUNDARY",
                "limits_conclusion",
                "l3_chain.services",
                json!({"mock_services": l3_mock_services, "environment_diffs": l3_env_diffs}),
                json!("full real isolated production parity"),
                i18n::ce_chain_mock_boundary_msg(&l3_mock_services, l3_env_diffs.len(), lang),
            );
        }
    }

    let max_http_err = criteria["max_http_error_rate"].as_f64().unwrap();
    let max_p95 = criteria["max_p95_latency_ms"].as_f64();
    let p95_ms = latency_ms["p95"].as_f64();

    let http_breached =
        reason == Some("error_rate") || http_error_rate.is_some_and(|r| r > max_http_err);
    let business_breached = biz_req_rate.is_some_and(|r| r < min_biz_rate)
        || biz_iter_rate.is_some_and(|r| r < min_biz_rate);
    let latency_breached = reason == Some("latency_p95")
        || matches!((max_p95, p95_ms), (Some(lim), Some(p)) if p > lim);

    if business_breached && !http_breached {
        add_counterexample(
            &mut counterexamples,
            "HTTP_OK_BUSINESS_FAILED",
            "invalidates_bound",
            "business.request_success_rate",
            round_val(biz_req_rate, 4),
            json!(min_biz_rate),
            i18n::ce_msg("HTTP_OK_BUSINESS_FAILED", lang),
        );
    }

    let mut degraded_deps = Vec::new();
    let mut degraded_mock_deps = Vec::new();
    let mut observed_mock_dep = false;
    if let Some(items) = deps_facts["items"].as_array() {
        for dep in items {
            let is_mock = dep["mode"].as_str() == Some("mock");
            if is_mock {
                observed_mock_dep = true;
            }
            let err_peak = dep["metrics"]
                .get("error_rate")
                .and_then(|v| v["peak"].as_f64());
            let sat_peak = dep["metrics"]
                .get("saturation")
                .and_then(|v| v["peak"].as_f64());
            let lat_peak = dep["metrics"]
                .get("latency_p95_ms")
                .and_then(|v| v["peak"].as_f64());
            let lat_pre = dep["pre_window"]
                .get("latency_p95_ms")
                .and_then(|v| v["mean"].as_f64());
            let cpu_thr = dep["metrics"]
                .get("cpu_throttling")
                .and_then(|v| v["peak"].as_f64());
            let cpu_rat = dep["metrics"]
                .get("cpu")
                .and_then(|v| v["peak_ratio_of_limit"].as_f64());
            let mem_rat = dep["metrics"]
                .get("memory")
                .and_then(|v| v["peak_ratio_of_limit"].as_f64());
            let rst = dep["metrics"]
                .get("restarts_delta")
                .and_then(|v| v.as_f64());
            let lat_spike = matches!((lat_peak, lat_pre), (Some(lp), Some(pre)) if pre > 0.0 && lp >= pre * 2.0);
            if err_peak.is_some_and(|e| e > 0.0)
                || sat_peak.is_some_and(|s| s >= 0.85)
                || lat_spike
                || cpu_thr.is_some_and(|t| t >= 0.15)
                || cpu_rat.is_some_and(|c| c >= 0.80)
                || mem_rat.is_some_and(|m| m >= 0.85)
                || rst.is_some_and(|r| r > 0.0)
            {
                let item = json!({
                    "name": dep["name"],
                    "kind": dep["kind"],
                    "mode": dep["mode"],
                    "error_rate_peak": err_peak,
                    "saturation_peak": sat_peak,
                    "latency_p95_ms_peak": lat_peak,
                    "cpu_throttling_peak": cpu_thr,
                    "cpu_limit_ratio_peak": cpu_rat,
                    "memory_limit_ratio_peak": mem_rat,
                    "restarts_delta": rst,
                });
                if is_mock {
                    degraded_mock_deps.push(item);
                } else {
                    degraded_deps.push(item);
                }
            }
        }
    }
    if (!l2_mock_domains.is_empty() || !l3_mock_services.is_empty()) && !observed_mock_dep {
        gaps.insert("mock_dependency_unobserved".into());
    }
    let mock_dep_saturated = !degraded_mock_deps.is_empty();
    if mock_dep_saturated {
        gaps.insert("mock_dependency_saturated".into());
        let mock_names_actual: Vec<String> = degraded_mock_deps
            .iter()
            .map(|d| d["name"].as_str().unwrap_or("mock").to_string())
            .collect();
        add_counterexample(
            &mut counterexamples,
            "MOCK_DEPENDENCY_SATURATED",
            "invalidates_bound",
            "dependencies.mock_saturation",
            json!(mock_names_actual),
            json!("cpu<80%, mem<85%, cfs_throttle<15%, restarts=0, errors=0"),
            i18n::ce_mock_dep_saturated_msg(&degraded_mock_deps, lang),
        );
    }

    let hard_invalid = generator_saturated
        || concurrency_capped
        || mock_dep_saturated
        || misrouting_failed
        || late_cb_failed;
    let soft_invalid = arrival_shortfall || arrival_unstable;
    let l2_breached = terminal_breached
        || drain_incomplete
        || cleanup_failed
        || residue_detected
        || trace_unavailable;
    let breached = http_breached
        || business_breached
        || latency_breached
        || l2_breached
        || (exec_status == "failed" && reason == Some("process_exit") && !soft_invalid);

    let verdict = if hard_invalid {
        "invalid_measurement"
    } else if !has_exec_timeseries || early_non_breach_stop {
        "inconclusive"
    } else if breached {
        for item in &mut counterexamples {
            if matches!(
                item["code"].as_str(),
                Some("ARRIVAL_RATE_SHORTFALL" | "ARRIVAL_RATE_UNSTABLE")
            ) {
                item["severity"] = json!("limits_conclusion");
            }
        }
        "threshold_breached"
    } else if soft_invalid {
        "invalid_measurement"
    } else if !steady_valid || !service_valid {
        "inconclusive"
    } else {
        "verified_lower_bound"
    };

    // Timing shares
    let mut connect_tls_p95_ms: Option<f64> = None;
    let mut ttfb_p50_ms: Option<f64> = None;
    let mut ttfb_p95_ms: Option<f64> = None;
    let mut receiving_p95_ms: Option<f64> = None;
    let mut connect_tls_share: Option<f64> = None;
    let mut ttfb_share: Option<f64> = None;
    let mut receiving_share: Option<f64> = None;

    if let (Some(tb), Some(p95)) = (timing_breakdown.as_ref(), p95_ms) {
        if p95 > 0.0 {
            let b_p95 = tb.get("blocked").and_then(|v| v["p95"].as_f64());
            let c_p95 = tb.get("connecting").and_then(|v| v["p95"].as_f64());
            let t_p95 = tb.get("tls_handshaking").and_then(|v| v["p95"].as_f64());
            let w_p50 = tb.get("waiting").and_then(|v| v["p50"].as_f64());
            let w_p95 = tb.get("waiting").and_then(|v| v["p95"].as_f64());
            let r_p95 = tb.get("receiving").and_then(|v| v["p95"].as_f64());
            if b_p95.is_some() || c_p95.is_some() || t_p95.is_some() {
                let conn = b_p95.unwrap_or(0.0) + c_p95.unwrap_or(0.0) + t_p95.unwrap_or(0.0);
                connect_tls_p95_ms = round_f64(Some(conn), 3);
                connect_tls_share = round_f64(Some((conn / p95).min(1.0)), 4);
            }
            if let Some(w50) = w_p50 {
                ttfb_p50_ms = round_f64(Some(w50), 3);
            }
            if let Some(w) = w_p95 {
                ttfb_p95_ms = round_f64(Some(w), 3);
                ttfb_share = round_f64(Some((w / p95).min(1.0)), 4);
            }
            if let Some(r) = r_p95 {
                receiving_p95_ms = round_f64(Some(r), 3);
                receiving_share = round_f64(Some((r / p95).min(1.0)), 4);
            }
        }
    }

    let svc_diag = service_facts.get("diagnostics");
    let throttle_peak = svc_diag.and_then(|d| d["cpu_throttling_peak"].as_f64());
    let net_drops_peak = svc_diag.and_then(|d| d["network_drops_peak"].as_f64());
    let restarts_delta = svc_diag.and_then(|d| d["restarts_delta"].as_f64());
    let node_cpu_peak = svc_diag.and_then(|d| d["host_node_cpu_peak"].as_f64());
    let host_node_count = svc_diag
        .and_then(|d| d["host_node_count"].as_i64())
        .unwrap_or(0);
    let hikari_pending = svc_diag.and_then(|d| d["hikaricp_pending_peak"].as_f64());
    let hikari_active_ratio = svc_diag.and_then(|d| d["hikaricp_active_ratio_peak"].as_f64());
    let gc_pause_peak = svc_diag.and_then(|d| d["jvm_gc_pause_peak"].as_f64());
    let threads_blocked = svc_diag.and_then(|d| d["jvm_threads_blocked_peak"].as_f64());
    let threads_waiting = svc_diag.and_then(|d| d["jvm_threads_waiting_peak"].as_f64());
    let server_http_avg_ms = svc_diag.and_then(|d| d["server_http_avg_ms_peak"].as_f64());
    let runtime_profile_issues = crate::signal_profiles::detect_runtime_profile_issues(svc_diag);
    let has_runtime_profiles = svc_diag
        .and_then(|d| d.get("runtime_profiles"))
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty());
    let mut missing_caps: Vec<String> = svc_diag
        .and_then(|d| d["capability_coverage"].as_object())
        .map(|m| {
            m.iter()
                .filter(|(k, v)| {
                    !v.as_bool().unwrap_or(false)
                        && !(has_runtime_profiles && k.as_str() == "jvm_runtime")
                })
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    missing_caps.sort();

    let service_cpu_ratio = service_facts["metrics"]
        .get("cpu")
        .and_then(|v| v["peak_ratio_of_limit"].as_f64());
    let service_mem_ratio = service_facts["metrics"]
        .get("memory")
        .and_then(|v| v["peak_ratio_of_limit"].as_f64());
    let max_svc_cpu = criteria["max_service_cpu_limit_ratio"].as_f64().unwrap();
    let max_svc_mem = criteria["max_service_memory_limit_ratio"].as_f64().unwrap();
    let oom_detected = service_facts["oom_detected"].as_bool().unwrap_or(false);

    let service_saturated = service_cpu_ratio.is_some_and(|r| r >= max_svc_cpu)
        || service_mem_ratio.is_some_and(|r| r >= max_svc_mem)
        || oom_detected;
    let pod_throttled = throttle_peak.is_some_and(|v| v >= 0.25);
    let pod_restarted = restarts_delta.is_some_and(|v| v > 0.0);
    let pod_net_dropped = net_drops_peak.is_some_and(|v| v > 0.0);
    let node_saturated = node_cpu_peak.is_some_and(|v| v >= 0.85);
    let hikari_blocked = hikari_pending.is_some_and(|v| v > 0.0);
    let gc_stalled = gc_pause_peak.is_some_and(|v| v >= 0.10);
    let jvm_locked = threads_blocked.is_some_and(|v| v > 0.0);
    let min_fast_step_ttfb_p50 = if by_step.len() >= 2 {
        by_step
            .iter()
            .filter(|s| s["requests"].as_i64().unwrap_or(0) >= 5)
            .filter_map(|s| s.pointer("/ttfb_ms/p50").and_then(|v| v.as_f64()))
            .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.min(x))))
    } else {
        None
    };
    let fast_sibling_rules_out_ingress = matches!(
        (min_fast_step_ttfb_p50, server_http_avg_ms),
        (Some(fast_p50), Some(srv)) if fast_p50 < 100.0 && fast_p50 <= srv * 1.5
    );
    let ingress_queued = !fast_sibling_rules_out_ingress
        && match (server_http_avg_ms, ttfb_p50_ms, ttfb_p95_ms) {
            (Some(srv), Some(p50), _) => p50 > 200.0 && srv < p50 * 0.25,
            (Some(srv), None, Some(p95)) => p95 > 400.0 && srv < p95 * 0.15,
            _ => false,
        };
    let timing_shares = json!({
        "connect_tls_p95_ms": connect_tls_p95_ms,
        "ttfb_p50_ms": ttfb_p50_ms,
        "ttfb_p95_ms": ttfb_p95_ms,
        "receiving_p95_ms": receiving_p95_ms,
        "connect_tls_share": connect_tls_share,
        "ttfb_share": ttfb_share,
        "receiving_share": receiving_share,
        "ingress_queued": ingress_queued,
    });
    let hikari_healthy =
        hikari_pending == Some(0.0) && hikari_active_ratio.is_some_and(|r| r < 0.6);
    let runtime_ruled_out =
        (hikari_healthy && gc_pause_peak.is_some() && !gc_stalled && threads_blocked == Some(0.0))
            || (has_runtime_profiles && runtime_profile_issues.is_empty());
    let conn_tls_heavy = connect_tls_share.is_some_and(|s| s >= 0.30);
    let transfer_heavy = receiving_share.is_some_and(|s| s >= 0.30);
    let ttfb_dominant = ttfb_share.is_some_and(|s| s >= 0.65);

    // 6-layer elimination audit
    let gen_status = if generator_saturated || concurrency_capped {
        "suspect"
    } else if !hr_samples.is_empty() || vu_utilization.is_some_and(|u| u < 0.85) {
        "cleared"
    } else {
        "unknown"
    };
    let net_status = if pod_net_dropped || conn_tls_heavy {
        "suspect"
    } else if connect_tls_share.is_some() {
        "cleared"
    } else {
        "unknown"
    };
    let transfer_status = if transfer_heavy {
        "suspect"
    } else if receiving_share.is_some() {
        "cleared"
    } else {
        "unknown"
    };
    let pod_status = if service_saturated || pod_throttled || pod_restarted {
        "suspect"
    } else if service_facts["status"].as_str() == Some("aligned") {
        "cleared"
    } else {
        "unknown"
    };
    let node_status = if node_saturated {
        "suspect"
    } else if node_cpu_peak.is_some() {
        "cleared"
    } else {
        "unknown"
    };
    let dep_items_slice = deps_facts["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let cache_engine_issues = crate::middleware::detect_cache_engine_issues(dep_items_slice);
    let mq_engine_issues = crate::middleware::detect_mq_engine_issues(dep_items_slice);
    let middleware_profile_issues =
        crate::signal_profiles::detect_middleware_profile_issues(dep_items_slice);
    let gateway_profile_issues =
        crate::signal_profiles::detect_gateway_profile_issues(svc_diag, dep_items_slice);
    let app_dep_status = if !degraded_deps.is_empty()
        || !cache_engine_issues.is_empty()
        || !mq_engine_issues.is_empty()
        || !middleware_profile_issues.is_empty()
        || !gateway_profile_issues.is_empty()
        || !runtime_profile_issues.is_empty()
        || hikari_blocked
        || gc_stalled
        || (breached && ttfb_dominant)
    {
        "suspect"
    } else if !missing_caps.is_empty() || (deps_doc.is_none() && dep_service_docs.is_empty()) {
        "blind_spot"
    } else {
        "cleared"
    };

    let has_partial_pod = service_cpu_ratio.is_some() || service_mem_ratio.is_some();
    let peak_vus_txt = peak_vus.map_or_else(|| "None".into(), |v| v.to_string());
    let gen_cpu_s = fmt_pct(gen_cpu_peak, lang);
    let conn_ms_s = fmt_ms(connect_tls_p95_ms, lang);
    let conn_sh_s = fmt_pct(connect_tls_share, lang);
    let net_drops_s = fmt_cnt(net_drops_peak, lang);
    let recv_ms_s = fmt_ms(receiving_p95_ms, lang);
    let recv_sh_s = fmt_pct(receiving_share, lang);
    let cpu_rat_s = fmt_pct(service_cpu_ratio, lang);
    let mem_rat_s = fmt_pct(service_mem_ratio, lang);
    let thr_s = fmt_pct(throttle_peak, lang);
    let rst_s = fmt_cnt(restarts_delta, lang);
    let node_cpu_s = fmt_pct(node_cpu_peak, lang);
    let ttfb_ms_s = fmt_ms(ttfb_p95_ms, lang);
    let ttfb_sh_s = fmt_pct(ttfb_share, lang);
    let srv_avg_s = fmt_ms(server_http_avg_ms, lang);
    let hik_act_s = fmt_pct(hikari_active_ratio, lang);
    let hik_pnd_s = fmt_cnt(hikari_pending, lang);
    let gc_s = fmt_pct(gc_pause_peak, lang);
    let blk_s = fmt_cnt(threads_blocked, lang);
    let wait_s = fmt_cnt(threads_waiting, lang);

    let make_layer = |layer: &str, status: &str| -> Value {
        json!({
            "layer": layer,
            "status": status,
            "evidence": i18n::layer_evidence(
                layer, lang, &peak_vus_txt, max_concurrency, dropped_iterations,
                &gen_cpu_s, hr_source, &conn_ms_s, &conn_sh_s, &net_drops_s,
                &recv_ms_s, &recv_sh_s, &cpu_rat_s, &mem_rat_s, &thr_s, &rst_s,
                &node_cpu_s, host_node_count, &ttfb_ms_s, &ttfb_sh_s, &srv_avg_s,
                &hik_act_s, &hik_pnd_s, &gc_s, &blk_s, &wait_s, &missing_caps,
            ),
            "summary": i18n::layer_summary(layer, status, has_partial_pod, &missing_caps, lang),
        })
    };

    let layer_audit = vec![
        make_layer("generator", gen_status),
        make_layer("network_tls", net_status),
        make_layer("payload_transfer", transfer_status),
        make_layer("pod_resources", pod_status),
        make_layer("host_node", node_status),
        make_layer("app_runtime_and_dependencies", app_dep_status),
    ];

    // Hypotheses
    if generator_saturated || concurrency_capped {
        hypotheses.push(json!({
            "code": "GENERATOR_BOTTLENECK",
            "confidence": "high",
            "summary": i18n::hyp_summary("GENERATOR_BOTTLENECK", lang),
            "supporting_evidence": [
                format!("peak_vus={peak_vus_txt}/{max_concurrency}"),
                format!("dropped_iterations={dropped_iterations}"),
                format!("generator_cpu_peak={}", fmt_opt_str(&round_val(gen_cpu_peak, 4))),
            ],
            "missing_evidence": if hr_samples.is_empty() { vec![i18n::hyp_missing_evidence("gen_headroom", lang)] } else { vec![] },
        }));
    }
    if mock_dep_saturated {
        let mock_ev: Vec<String> = degraded_mock_deps
            .iter()
            .map(|d| {
                let mut parts = Vec::new();
                if let Some(c) = d["cpu_limit_ratio_peak"].as_f64() {
                    parts.push(format!("cpu={:.1}%", c * 100.0));
                }
                if let Some(t) = d["cpu_throttling_peak"].as_f64() {
                    parts.push(format!("cfs_throttle={:.1}%", t * 100.0));
                }
                if let Some(m) = d["memory_limit_ratio_peak"].as_f64() {
                    parts.push(format!("mem={:.1}%", m * 100.0));
                }
                if let Some(r) = d["restarts_delta"].as_f64() {
                    if r > 0.0 {
                        parts.push(format!("restarts={r:.0}"));
                    }
                }
                if let Some(e) = d["error_rate_peak"].as_f64() {
                    if e > 0.0 {
                        parts.push(format!("err={e}"));
                    }
                }
                if let Some(p) = d["latency_p95_ms_peak"].as_f64() {
                    parts.push(format!("p95={p}ms"));
                }
                if parts.is_empty() {
                    parts.push(format!("sat={}", fmt_opt_str(&d["saturation_peak"])));
                }
                format!(
                    "{}({}/mock): {}",
                    d["name"].as_str().unwrap_or(""),
                    d["kind"].as_str().unwrap_or(""),
                    parts.join(", ")
                )
            })
            .collect();
        hypotheses.push(json!({
            "code": "MOCK_DEPENDENCY_SATURATED",
            "confidence": "high",
            "summary": i18n::hyp_mock_dep_saturated_summary(&degraded_mock_deps, lang),
            "supporting_evidence": mock_ev,
            "missing_evidence": [i18n::hyp_missing_evidence("mock_fixture_logs", lang)],
        }));
    }
    if pod_throttled {
        hypotheses.push(json!({
            "code": "CONTAINER_CPU_THROTTLING",
            "confidence": "high",
            "summary": i18n::hyp_summary("CONTAINER_CPU_THROTTLING", lang),
            "supporting_evidence": [format!("cpu_throttling_peak={}", throttle_peak.unwrap())],
            "missing_evidence": [i18n::hyp_missing_evidence("cpu_limit_threads", lang)],
        }));
    }
    if node_saturated {
        hypotheses.push(json!({
            "code": "NODE_NOISY_NEIGHBOR",
            "confidence": "high",
            "summary": i18n::hyp_summary("NODE_NOISY_NEIGHBOR", lang),
            "supporting_evidence": [format!("host_node_cpu_peak={}", node_cpu_peak.unwrap())],
            "missing_evidence": [i18n::hyp_missing_evidence("node_steal", lang)],
        }));
    }
    if hikari_blocked {
        hypotheses.push(json!({
            "code": "CONNECTION_POOL_EXHAUSTION",
            "confidence": "high",
            "summary": i18n::hyp_summary("CONNECTION_POOL_EXHAUSTION", lang),
            "supporting_evidence": [format!("hikaricp_pending_peak={}", hikari_pending.unwrap())],
            "missing_evidence": [i18n::hyp_missing_evidence("db_slow_query", lang)],
        }));
    }
    if gc_stalled {
        hypotheses.push(json!({
            "code": "JVM_GC_STALL",
            "confidence": "high",
            "summary": i18n::hyp_summary("JVM_GC_STALL", lang),
            "supporting_evidence": [format!("jvm_gc_pause_peak={}", gc_pause_peak.unwrap())],
            "missing_evidence": [i18n::hyp_missing_evidence("gc_logs", lang)],
        }));
    }
    if jvm_locked {
        hypotheses.push(json!({
            "code": "JVM_LOCK_CONTENTION",
            "confidence": "high",
            "summary": i18n::hyp_summary("JVM_LOCK_CONTENTION", lang),
            "supporting_evidence": [format!("jvm_threads_blocked_peak={}", threads_blocked.unwrap())],
            "missing_evidence": [i18n::hyp_missing_evidence("jstack", lang)],
        }));
    }
    if ingress_queued {
        let ingress_conf = if missing_caps.iter().any(|c| c == "ingress") {
            "medium"
        } else {
            "high"
        };
        let mut ev = Vec::new();
        if let Some(p50) = ttfb_p50_ms {
            ev.push(format!("ttfb_p50_ms={p50}"));
        }
        if let Some(p95) = ttfb_p95_ms {
            ev.push(format!("ttfb_p95_ms={p95}"));
        }
        ev.push(format!(
            "server_http_avg_ms={}",
            server_http_avg_ms.unwrap()
        ));
        hypotheses.push(json!({
            "code": "INGRESS_OR_GATEWAY_QUEUEING",
            "confidence": ingress_conf,
            "summary": i18n::hyp_summary("INGRESS_OR_GATEWAY_QUEUEING", lang),
            "supporting_evidence": ev,
            "missing_evidence": [i18n::hyp_missing_evidence("ingress_upstream", lang)],
        }));
    }
    if pod_net_dropped || conn_tls_heavy {
        hypotheses.push(json!({
            "code": "NETWORK_OR_TLS_BOTTLENECK",
            "confidence": "medium",
            "summary": i18n::hyp_summary("NETWORK_OR_TLS_BOTTLENECK", lang),
            "supporting_evidence": [
                format!("connect_tls_share={}", fmt_opt_str(&json!(connect_tls_share))),
                format!("network_drops_peak={}", fmt_opt_str(&json!(net_drops_peak))),
            ],
            "missing_evidence": [i18n::hyp_missing_evidence("keepalive_cfg", lang)],
        }));
    }
    if !degraded_deps.is_empty() {
        let ev: Vec<String> = degraded_deps
            .iter()
            .map(|d| {
                let mut parts = Vec::new();
                if let Some(c) = d["cpu_limit_ratio_peak"].as_f64() {
                    parts.push(format!("cpu={:.1}%", c * 100.0));
                }
                if let Some(t) = d["cpu_throttling_peak"].as_f64() {
                    parts.push(format!("cfs_throttle={:.1}%", t * 100.0));
                }
                if let Some(m) = d["memory_limit_ratio_peak"].as_f64() {
                    parts.push(format!("mem={:.1}%", m * 100.0));
                }
                if let Some(e) = d["error_rate_peak"].as_f64() {
                    parts.push(format!("err={e}"));
                }
                if let Some(p) = d["latency_p95_ms_peak"].as_f64() {
                    parts.push(format!("p95={p}ms"));
                }
                if parts.is_empty() {
                    parts.push(format!("sat={}", fmt_opt_str(&d["saturation_peak"])));
                }
                format!(
                    "{}({}): {}",
                    d["name"].as_str().unwrap_or(""),
                    d["kind"].as_str().unwrap_or(""),
                    parts.join(", ")
                )
            })
            .collect();
        let dep_hyp = json!({
            "code": "DEPENDENCY_BOTTLENECK",
            "confidence": if business_breached || http_breached || latency_breached { "high" } else { "medium" },
            "summary": i18n::hyp_dep_bottleneck_summary(&degraded_deps, lang),
            "supporting_evidence": ev,
            "missing_evidence": [i18n::hyp_missing_evidence("dep_logs", lang)],
        });
        // Surface concrete dependency saturation/throttling ahead of downstream app symptoms
        // (such as connection pool queueing or async backlog) while keeping measurement-invalidating
        // harness bottlenecks (GENERATOR_BOTTLENECK / MOCK_DEPENDENCY_SATURATED) first.
        let insert_idx = hypotheses
            .iter()
            .position(|h| {
                !matches!(
                    h["code"].as_str(),
                    Some("GENERATOR_BOTTLENECK" | "MOCK_DEPENDENCY_SATURATED")
                )
            })
            .unwrap_or(hypotheses.len());
        hypotheses.insert(insert_idx, dep_hyp);
    }
    if service_saturated {
        hypotheses.push(json!({
            "code": "SERVICE_RESOURCE_SATURATION",
            "confidence": "high",
            "summary": i18n::hyp_summary("SERVICE_RESOURCE_SATURATION", lang),
            "supporting_evidence": [
                format!("service_cpu_peak_ratio={}", fmt_opt_str(&json!(service_cpu_ratio))),
                format!("service_memory_peak_ratio={}", fmt_opt_str(&json!(service_mem_ratio))),
                format!("oom_detected={oom_detected}"),
            ],
            "missing_evidence": [i18n::hyp_missing_evidence("cpu_mem_profile", lang)],
        }));
    }
    if misrouting_failed || late_cb_failed || cleanup_failed || residue_detected {
        hypotheses.push(json!({
            "code": "L2_ISOLATION_OR_CLEANUP_DEFECT",
            "confidence": "high",
            "summary": i18n::hyp_summary("L2_ISOLATION_OR_CLEANUP_DEFECT", lang),
            "supporting_evidence": [
                format!("misrouting_failed={misrouting_failed}"),
                format!("late_cb_failed={late_cb_failed}"),
                format!("cleanup_failed={cleanup_failed}"),
                format!("residue_detected={residue_detected}"),
            ],
            "missing_evidence": [],
        }));
    }
    if let Some(ca) = chain_analysis.as_ref() {
        if let Some(bh) = ca.get("bottleneck_hop").filter(|v| v.is_object()) {
            let sh = bh["share_of_e2e"].as_f64();
            let share_pct = match sh {
                Some(v) => format!("{:.1}%", v * 100.0),
                None => i18n::unknown_label(lang).into(),
            };
            let retries_cnt = ca["resilience"]["total_retries"].as_i64().unwrap_or(0);
            if breached || sh.is_some_and(|v| v >= 0.45) {
                let svc_n = bh["service"].as_str().unwrap_or("");
                let kind_n = bh["kind"].as_str().unwrap_or("");
                let mode_n = bh["mode"].as_str().unwrap_or("");
                let missing = if mode_n == "mock" {
                    vec![i18n::hyp_mock_svc_missing(svc_n, lang)]
                } else {
                    vec![]
                };
                hypotheses.push(json!({
                    "code": "CHAIN_HOP_BOTTLENECK",
                    "confidence": "high",
                    "summary": i18n::hyp_chain_hop_summary(
                        svc_n,
                        kind_n,
                        &fmt_opt_str(&bh["p95_ms"]),
                        &share_pct,
                        bh["error_count"].as_i64().unwrap_or(0),
                        retries_cnt,
                        lang,
                    ),
                    "supporting_evidence": [
                        format!("service={svc_n}, kind={kind_n}, mode={mode_n}"),
                        format!("p95_ms={}, share_of_e2e={}", fmt_opt_str(&bh["p95_ms"]), fmt_opt_str(&bh["share_of_e2e"])),
                        format!("retries={retries_cnt}, consumer_restarts={}", ca["resilience"]["consumer_restarts"].as_i64().unwrap_or(0)),
                    ],
                    "missing_evidence": missing,
                }));
            }
        }
        let total_tr = ca["total_traces"].as_u64().unwrap_or(0);
        let retries_cnt = ca["resilience"]["total_retries"].as_i64().unwrap_or(0);
        let hop_to = ca["resilience"]["total_hop_timeouts"].as_i64().unwrap_or(0);
        let hop_bp = ca["resilience"]["total_hop_backpressure"]
            .as_i64()
            .unwrap_or(0);
        let retry_ratio = if total_tr > 0 {
            retries_cnt as f64 / total_tr as f64
        } else {
            0.0
        };
        if total_tr > 0
            && (retry_ratio > 0.50 || (retry_ratio > 0.20 && (hop_to > 0 || hop_bp > 0)))
        {
            let mut seen_svcs: HashSet<String> = HashSet::new();
            let affected_svcs: Vec<String> = ca["hops"]
                .as_array()
                .map(|rows| {
                    rows.iter()
                        .filter(|r| {
                            r["timeout_count"].as_i64().unwrap_or(0) > 0
                                || r["backpressure_count"].as_i64().unwrap_or(0) > 0
                                || r["error_count"].as_i64().unwrap_or(0) > 0
                        })
                        .filter_map(|r| r["service"].as_str().map(String::from))
                        .filter(|s| seen_svcs.insert(s.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let affected_label = if affected_svcs.is_empty() {
                ca["bottleneck_hop"]["service"]
                    .as_str()
                    .unwrap_or("downstream")
                    .to_string()
            } else {
                affected_svcs.join(", ")
            };
            hypotheses.push(json!({
                "code": "CHAIN_RETRY_STORM",
                "confidence": "high",
                "summary": i18n::hyp_chain_retry_storm_summary(
                    &affected_label,
                    retries_cnt,
                    total_tr,
                    hop_to,
                    hop_bp,
                    lang,
                ),
                "supporting_evidence": [
                    format!("total_retries={retries_cnt}, total_traces={total_tr}, retries_per_trace={:.2}", retry_ratio),
                    format!("hop_timeouts={hop_to}, hop_backpressure={hop_bp}"),
                    format!("affected_services={affected_label}"),
                ],
                "missing_evidence": [],
            }));
        }
    }
    let mut async_worker_sizing: Option<Value> = None;
    if let Some(wl) = write_lifecycle.as_mut() {
        let submit_ok_cnt = wl["submit_ok"].as_i64().unwrap_or(0);
        let submit_rate_val = wl["submit_success_rate"].as_f64().unwrap_or(0.0);
        let comp_obs = wl["completion_latency_ms"]["observed"]
            .as_i64()
            .unwrap_or(0);
        let comp_p50_ms = wl["completion_latency_ms"]["p50"].as_f64();
        let comp_p95_ms = wl["completion_latency_ms"]["p95"].as_f64();
        if submit_ok_cnt > 0 && submit_rate_val >= 0.5 && comp_obs > 0 {
            if let Some(p50_ms) = comp_p50_ms.filter(|&v| v > 0.0) {
                let replicas = service_facts["replica_count"]
                    .as_i64()
                    .filter(|&r| r > 0)
                    .unwrap_or(1);
                let eff_rps = steady_rps
                    .filter(|&v| v > 0.0)
                    .or_else(|| {
                        actual_duration
                            .filter(|&d| d > 0.0)
                            .map(|d| (actual_requests as f64) / d)
                    })
                    .unwrap_or(0.0);
                if eff_rps > 0.0 {
                    let target_rps = (planned_rps as f64).max(eff_rps);
                    let q_amp = comp_p95_ms.map(|p95| p95 / p50_ms);
                    let backlog_signal = terminal_breached
                        || drain_incomplete
                        || q_amp.is_some_and(|q| q >= 2.5 && comp_p95_ms.unwrap_or(0.0) >= 2000.0);

                    let db_pool_constrained =
                        hikari_blocked || hikari_active_ratio.is_some_and(|r| r >= 0.85);
                    let cpu_constrained = service_cpu_ratio.is_some_and(|r| r >= 0.70);
                    let mem_constrained =
                        service_mem_ratio.is_some_and(|r| r >= 0.80) || oom_detected;
                    let lock_constrained = jvm_locked;
                    let resource_constrained = db_pool_constrained
                        || cpu_constrained
                        || mem_constrained
                        || lock_constrained;

                    let (limiting_resource, safe_scale) = if db_pool_constrained {
                        ("db_pool", 1.0)
                    } else if cpu_constrained {
                        ("cpu", 1.0)
                    } else if mem_constrained {
                        ("memory", 1.0)
                    } else if lock_constrained {
                        ("locks", 1.0)
                    } else {
                        let mut lim = "unobserved";
                        let mut min_scale = f64::INFINITY;
                        if let Some(hr) = hikari_active_ratio.filter(|&r| r > 0.05) {
                            let s = 0.70 / hr;
                            if s < min_scale {
                                min_scale = s;
                                lim = "db_pool";
                            }
                        }
                        if let Some(cr) = service_cpu_ratio.filter(|&r| r > 0.05) {
                            let s = 0.70 / cr;
                            if s < min_scale {
                                min_scale = s;
                                lim = "cpu";
                            }
                        }
                        if let Some(mr) = service_mem_ratio.filter(|&r| r > 0.10) {
                            let s = 0.80 / mr;
                            if s < min_scale {
                                min_scale = s;
                                lim = "memory";
                            }
                        }
                        let scale = if min_scale.is_finite() {
                            min_scale.clamp(1.0, 2.0)
                        } else {
                            1.5
                        };
                        (lim, scale)
                    };

                    let inflight_total = eff_rps * (p50_ms / 1000.0);
                    let inflight_per_replica = inflight_total / (replicas as f64);
                    let target_per_replica = (target_rps * (p50_ms / 1000.0)) / (replicas as f64);

                    let mut headroom_parts: Vec<String> = Vec::new();
                    if let Some(cr) = service_cpu_ratio {
                        headroom_parts.push(format!("CPU {:.1}%", cr * 100.0));
                    }
                    if let Some(mr) = service_mem_ratio {
                        headroom_parts.push(format!("Mem {:.1}%", mr * 100.0));
                    }
                    if let Some(hr) = hikari_active_ratio {
                        let p_txt = hikari_pending
                            .map(|p| format!("/pending={p:.0}"))
                            .unwrap_or_default();
                        headroom_parts.push(format!("DB pool {:.0}%{p_txt}", hr * 100.0));
                    }
                    let headroom_summary = if headroom_parts.is_empty() {
                        i18n::unknown_label(lang).to_string()
                    } else {
                        headroom_parts.join(", ")
                    };

                    let status = if !backlog_signal {
                        "healthy"
                    } else if resource_constrained {
                        "resource_constrained"
                    } else {
                        "underprovisioned"
                    };

                    let (rec_per_replica, min_rec, max_rec, rec_total) =
                        if status == "underprovisioned" {
                            let min_r = (inflight_per_replica.ceil() as i64).max(1);
                            let raw_target = (target_per_replica.ceil() as i64).max(min_r);
                            let headroom_cap =
                                ((inflight_per_replica * safe_scale).floor() as i64).max(min_r);
                            let max_r = raw_target.min(headroom_cap).max(min_r);
                            let step = if max_r > min_r {
                                ((max_r - min_r) / 3).max(1)
                            } else {
                                0
                            };
                            let rec = (min_r + step).min(max_r);
                            (Some(rec), Some(min_r), Some(max_r), Some(rec * replicas))
                        } else {
                            (None, None, None, None)
                        };

                    let summary_txt = i18n::rpt_l2_worker_detail(
                        status,
                        inflight_per_replica,
                        q_amp,
                        replicas,
                        rec_per_replica,
                        min_rec,
                        max_rec,
                        rec_total,
                        limiting_resource,
                        &headroom_summary,
                        lang,
                    );

                    let sizing = json!({
                        "status": status,
                        "replicas": replicas,
                        "observed_rps": round_val(Some(eff_rps), 3),
                        "target_rps": round_val(Some(target_rps), 3),
                        "completion_p50_ms": round_val(Some(p50_ms), 3),
                        "completion_p95_ms": round_val(comp_p95_ms, 3),
                        "queue_amplification_ratio": round_val(q_amp, 2),
                        "observed_inflight_total": round_val(Some(inflight_total), 2),
                        "observed_inflight_per_replica": round_val(Some(inflight_per_replica), 2),
                        "recommended_per_replica": rec_per_replica,
                        "recommended_min_per_replica": min_rec,
                        "recommended_max_per_replica": max_rec,
                        "recommended_total": rec_total,
                        "limiting_resource": limiting_resource,
                        "headroom_summary": headroom_summary,
                        "summary": summary_txt,
                    });
                    wl["worker_concurrency"] = sizing.clone();
                    async_worker_sizing = Some(sizing);
                }
            }
        }
    }

    let async_fairness_starvation: Option<(String, Value)> = write_lifecycle
        .as_ref()
        .and_then(|wl| wl.get("async_fairness"))
        .filter(|af| af.get("starvation_suspected").and_then(|v| v.as_bool()) == Some(true))
        .map(|af| {
            let step = af["step"].as_str().unwrap_or("async").to_string();
            let summary = i18n::hyp_async_starvation_summary(
                &step,
                af["overtaken_timed_out"].as_u64().unwrap_or(0),
                af["eligible_timed_out"].as_u64().unwrap_or(0),
                af["timed_out_overtaken_ratio"].as_f64(),
                af["ok_overtake_ratio"].as_f64(),
                af["ok_p10_ms"].as_f64(),
                af["ok_p90_ms"].as_f64(),
                af["early_half_timeout_rate"].as_f64().unwrap_or(0.0),
                af["late_half_timeout_rate"].as_f64().unwrap_or(0.0),
                lang,
            );
            (summary, af.clone())
        });

    if let Some((ref summary_txt, ref af)) = async_fairness_starvation {
        if let Some(wl) = write_lifecycle.as_mut() {
            wl["async_fairness"]["summary"] = json!(summary_txt);
        }
        let mut ev = vec![
            format!("step={}", af["step"].as_str().unwrap_or("async")),
            format!(
                "overtaken_timed_out={}/{}",
                af["overtaken_timed_out"].as_u64().unwrap_or(0),
                af["eligible_timed_out"].as_u64().unwrap_or(0)
            ),
            format!(
                "timed_out_overtaken_ratio={}",
                fmt_opt_str(&af["timed_out_overtaken_ratio"])
            ),
            format!(
                "ok_overtake_ratio={}",
                fmt_opt_str(&af["ok_overtake_ratio"])
            ),
        ];
        if let (Some(p10), Some(p90)) = (af["ok_p10_ms"].as_f64(), af["ok_p90_ms"].as_f64()) {
            ev.push(format!("ok_p10_ms={p10:.1}, ok_p90_ms={p90:.1}"));
        }
        hypotheses.push(json!({
            "code": "ASYNC_QUEUE_STARVATION_OR_UNFAIR_SCHEDULING",
            "confidence": "high",
            "summary": summary_txt,
            "supporting_evidence": ev,
            "missing_evidence": [i18n::hyp_missing_evidence("worker_logs", lang)],
        }));
    } else if let Some(ws) = async_worker_sizing
        .as_ref()
        .filter(|v| v["status"].as_str() == Some("underprovisioned"))
    {
        let rec_r = ws["recommended_per_replica"].as_i64().unwrap_or(1);
        let min_r = ws["recommended_min_per_replica"].as_i64().unwrap_or(rec_r);
        let max_r = ws["recommended_max_per_replica"].as_i64().unwrap_or(rec_r);
        let rec_tot = ws["recommended_total"].as_i64().unwrap_or(rec_r);
        let reps = ws["replicas"].as_i64().unwrap_or(1);
        let inf_r = ws["observed_inflight_per_replica"].as_f64().unwrap_or(0.0);
        let q_amp = ws["queue_amplification_ratio"].as_f64();
        let hr_sum = ws["headroom_summary"].as_str().unwrap_or("");
        hypotheses.push(json!({
            "code": "ASYNC_WORKER_CONCURRENCY_UNDERPROVISIONED",
            "confidence": "high",
            "summary": i18n::hyp_worker_concurrency_summary(
                rec_r, min_r, max_r, rec_tot, reps, inf_r, q_amp, hr_sum, lang,
            ),
            "supporting_evidence": [
                format!("observed_inflight_per_replica={inf_r:.2}"),
                format!("queue_amplification_ratio={}", fmt_opt_str(&ws["queue_amplification_ratio"])),
                format!("recommended_per_replica={rec_r} (range={min_r}-{max_r}, total={rec_tot})"),
                format!("headroom={hr_sum}"),
            ],
            "missing_evidence": [i18n::hyp_missing_evidence("worker_logs", lang)],
        }));
    } else if terminal_breached || drain_incomplete {
        hypotheses.push(json!({
            "code": "ASYNC_TERMINAL_OR_BACKLOG_BOTTLENECK",
            "confidence": "high",
            "summary": i18n::hyp_summary("ASYNC_TERMINAL_OR_BACKLOG_BOTTLENECK", lang),
            "supporting_evidence": [
                format!("terminal_breached={terminal_breached}"),
                format!("drain_incomplete={drain_incomplete}"),
            ],
            "missing_evidence": [i18n::hyp_missing_evidence("worker_logs", lang)],
        }));
    }
    let slow_traces: Vec<Value> = execution
        .pointer("/summary/slow_traces")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let trace_breakdown: Option<Value> = if let Some(td) = traces_doc.as_ref() {
        let found_tr = td["found_traces"].as_u64().unwrap_or(0);
        let queried_tr = td["queried_traces"].as_u64().unwrap_or(0);
        let backend_status = td
            .get("backend_status")
            .and_then(|v| v.as_str())
            .unwrap_or(if found_tr > 0 { "ok" } else { "empty" });
        let backend_name = td["backend"].as_str().unwrap_or("trace");
        let backend_err = td.get("backend_error").and_then(|v| v.as_str());
        if found_tr == 0 && backend_status == "unreachable" {
            gaps.insert("trace_backend_unavailable".into());
            add_counterexample(
                &mut counterexamples,
                "TRACE_BACKEND_UNAVAILABLE",
                "limits_conclusion",
                "trace_breakdown.backend_status",
                json!(backend_err.unwrap_or("unreachable")),
                json!("ok"),
                i18n::ce_trace_backend_unavailable(backend_name, backend_err, lang),
            );
        } else if found_tr == 0 && queried_tr > 0 {
            gaps.insert("traces_not_found".into());
            add_counterexample(
                &mut counterexamples,
                "TRACES_NOT_FOUND",
                "limits_conclusion",
                "trace_breakdown.found_traces",
                json!(0),
                json!(">=1"),
                i18n::ce_traces_not_found(backend_name, queried_tr, lang),
            );
        }
        Some(json!({
            "available": found_tr > 0,
            "backend": td.get("backend").cloned().unwrap_or(Value::Null),
            "backend_status": backend_status,
            "backend_error": td.get("backend_error").cloned().unwrap_or(Value::Null),
            "queried_traces": queried_tr,
            "found_traces": found_tr,
            "total_spans": td.get("total_spans").cloned().unwrap_or(json!(0)),
            "top_spans": td.get("top_spans").cloned().unwrap_or_else(|| json!([])),
            "by_step": td.get("by_step").cloned().unwrap_or_else(|| json!({})),
            "n_plus_one_suspects": td.get("n_plus_one_suspects").cloned().unwrap_or_else(|| json!([])),
            "traces": td.get("traces").cloned().unwrap_or_else(|| json!([])),
            "slow_traces": slow_traces,
        }))
    } else if !slow_traces.is_empty() {
        Some(json!({
            "available": false,
            "backend": Value::Null,
            "backend_status": "uncollected",
            "backend_error": Value::Null,
            "queried_traces": 0,
            "found_traces": 0,
            "total_spans": 0,
            "top_spans": [],
            "by_step": {},
            "n_plus_one_suspects": [],
            "traces": [],
            "slow_traces": slow_traces,
        }))
    } else {
        None
    };

    let mut trace_span_dominant = false;
    let mut dominant_trace_span: Option<(String, String, f64, f64, f64, bool)> = None;
    if let Some(tb) = trace_breakdown.as_ref() {
        let found_tr = tb["found_traces"].as_u64().unwrap_or(0);
        if found_tr >= 1 {
            if let Some(top) = tb["top_spans"].as_array().and_then(|a| a.first()) {
                let share = top["share_of_trace_avg"].as_f64().unwrap_or(0.0);
                let tot_ms = top["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0);
                let n_plus_one = top["n_plus_one_suspect"].as_bool().unwrap_or(false);
                if (share >= 0.30 && tot_ms >= 50.0) || (n_plus_one && tot_ms >= 30.0) {
                    trace_span_dominant = true;
                    let op = top["operation"].as_str().unwrap_or("span");
                    let kind = top["kind"].as_str().unwrap_or("internal");
                    let avg_calls = top["avg_calls_per_trace"].as_f64().unwrap_or(1.0);
                    let p95_span = top["p95_ms"].as_f64().unwrap_or(tot_ms);
                    dominant_trace_span = Some((
                        op.to_string(),
                        kind.to_string(),
                        avg_calls,
                        tot_ms,
                        share,
                        n_plus_one,
                    ));
                    let share_pct = format!("{:.1}%", share * 100.0);
                    let conf = if found_tr >= 2 { "high" } else { "medium" };
                    hypotheses.push(json!({
                        "code": "TRACE_SPAN_BOTTLENECK",
                        "confidence": conf,
                        "summary": i18n::hyp_trace_span_summary(
                            op,
                            kind,
                            avg_calls,
                            p95_span,
                            tot_ms,
                            &share_pct,
                            n_plus_one,
                            found_tr,
                            lang,
                        ),
                        "supporting_evidence": [
                            format!("operation={op}, kind={kind}"),
                            format!("avg_calls_per_trace={avg_calls:.2}, p95_ms={p95_span:.1}, total_ms_per_trace_avg={tot_ms:.1}"),
                            format!("share_of_trace_avg={share:.4}, found_traces={found_tr}, n_plus_one_suspect={n_plus_one}"),
                        ],
                        "missing_evidence": [],
                    }));
                }
            }
        }
    }

    // Generic database engine bottleneck attribution (engine-neutral: MySQL/MariaDB, PostgreSQL, etc.)
    // with automatic cross-correlation against slow SQL spans from `lc traces`.
    let top_db_sql_span: Option<String> = trace_breakdown
        .as_ref()
        .and_then(|tb| tb["top_spans"].as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|sp| sp["kind"].as_str() == Some("db"))
                .and_then(|sp| sp["operation"].as_str())
                .map(|s| s.to_string())
        });
    let l2_term_failed_any = write_lifecycle
        .as_ref()
        .and_then(|wl| wl.get("terminal_failed"))
        .and_then(|v| v.as_u64())
        .is_some_and(|n| n > 0);
    let mut db_engine_issues: Vec<Value> = Vec::new();
    if let Some(items) = deps_facts["items"].as_array() {
        for dep in items {
            if dep["mode"].as_str() == Some("mock") {
                continue;
            }
            let dbe = dep
                .pointer("/metrics/db_engine")
                .and_then(|v| v.as_object());
            let host_io = dep
                .pointer("/metrics/host_iowait/peak")
                .and_then(|v| v.as_f64());
            let cpu_rat = dep
                .pointer("/metrics/cpu/peak_ratio_of_limit")
                .and_then(|v| v.as_f64());
            if dbe.is_none()
                && !(dep["kind"].as_str() == Some("db") && host_io.is_some_and(|v| v >= 0.15))
            {
                continue;
            }
            let engine = dbe
                .and_then(|m| m.get("engine"))
                .and_then(|v| v.as_str())
                .unwrap_or("db");
            let conn_r = dbe
                .and_then(|m| m.get("connections_active_ratio_peak"))
                .and_then(|v| v.as_f64());
            let full_scan = dbe
                .and_then(|m| m.get("full_scan_rows_per_sec_peak"))
                .and_then(|v| v.as_f64());
            let tmp_spill = dbe
                .and_then(|m| m.get("disk_tmp_spills_per_sec_peak"))
                .and_then(|v| v.as_f64());
            let lock_ms = dbe
                .and_then(|m| m.get("lock_wait_ms_per_sec_peak"))
                .and_then(|v| v.as_f64());
            let fsyncs = dbe
                .and_then(|m| m.get("disk_fsyncs_per_sec_peak"))
                .and_then(|v| v.as_f64());
            let deadlocks = dbe
                .and_then(|m| m.get("deadlocks_per_sec_peak"))
                .and_then(|v| v.as_f64());

            let mut symptoms: Vec<&str> = Vec::new();
            if tmp_spill.is_some_and(|v| v >= 10.0) {
                symptoms.push("tmp_spill");
            }
            if full_scan.is_some_and(|v| v >= 50_000.0) {
                symptoms.push("full_scan");
            }
            if lock_ms.is_some_and(|v| v >= 250.0) || deadlocks.is_some_and(|v| v > 0.0) {
                symptoms.push("lock_wait");
            }
            if host_io.is_some_and(|v| v >= 0.15)
                || (fsyncs.is_some_and(|v| v >= 200.0)
                    && cpu_rat.unwrap_or(0.0) < 0.65
                    && (http_breached
                        || business_breached
                        || latency_breached
                        || l2_term_failed_any))
            {
                symptoms.push("disk_fsync");
            }
            if conn_r.is_some_and(|v| v >= 0.85) {
                symptoms.push("conn_sat");
            }
            if !symptoms.is_empty() {
                db_engine_issues.push(json!({
                    "name": dep["name"],
                    "engine": engine,
                    "symptoms": symptoms,
                    "connections_active_ratio_peak": conn_r,
                    "full_scan_rows_per_sec_peak": full_scan,
                    "disk_tmp_spills_per_sec_peak": tmp_spill,
                    "lock_wait_ms_per_sec_peak": lock_ms,
                    "disk_fsyncs_per_sec_peak": fsyncs,
                    "deadlocks_per_sec_peak": deadlocks,
                    "host_iowait_peak": host_io,
                    "cpu_limit_ratio_peak": cpu_rat,
                    "slow_sql_span": top_db_sql_span,
                }));
            }
        }
    }

    if !db_engine_issues.is_empty() {
        let mut ev: Vec<String> = Vec::new();
        for iss in &db_engine_issues {
            let name = iss["name"].as_str().unwrap_or("db");
            let eng = iss["engine"].as_str().unwrap_or("db");
            let mut parts = Vec::new();
            if let Some(v) = iss["disk_tmp_spills_per_sec_peak"].as_f64() {
                if v >= 10.0 {
                    parts.push(format!("disk_tmp_spills={v:.1}/s"));
                }
            }
            if let Some(v) = iss["full_scan_rows_per_sec_peak"].as_f64() {
                if v >= 50_000.0 {
                    parts.push(format!("full_scan_rows={v:.0}/s"));
                }
            }
            if let Some(v) = iss["lock_wait_ms_per_sec_peak"].as_f64() {
                if v >= 250.0 {
                    parts.push(format!("lock_wait={v:.1}ms/s"));
                }
            }
            if let Some(v) = iss["deadlocks_per_sec_peak"].as_f64() {
                if v > 0.0 {
                    parts.push(format!("deadlocks={v:.2}/s"));
                }
            }
            if let Some(v) = iss["disk_fsyncs_per_sec_peak"].as_f64() {
                if v >= 200.0 {
                    parts.push(format!("disk_fsyncs={v:.0}/s"));
                }
            }
            if let Some(v) = iss["host_iowait_peak"].as_f64() {
                if v >= 0.15 {
                    parts.push(format!("host_iowait={:.1}%", v * 100.0));
                }
            }
            if let Some(v) = iss["connections_active_ratio_peak"].as_f64() {
                if v >= 0.85 {
                    parts.push(format!("connections={:.1}%", v * 100.0));
                }
            }
            ev.push(format!("{name}({eng}): {}", parts.join(", ")));
        }
        if let Some(ref sql) = top_db_sql_span {
            ev.push(format!("correlated_slow_sql={sql}"));
        }
        let db_hyp = json!({
            "code": "DB_ENGINE_BOTTLENECK",
            "confidence": "high",
            "summary": i18n::hyp_db_engine_summary(&db_engine_issues, top_db_sql_span.as_deref(), lang),
            "supporting_evidence": ev,
            "missing_evidence": [],
        });
        let insert_idx = hypotheses
            .iter()
            .position(|h| {
                !matches!(
                    h["code"].as_str(),
                    Some(
                        "GENERATOR_BOTTLENECK"
                            | "MOCK_DEPENDENCY_SATURATED"
                            | "DEPENDENCY_BOTTLENECK"
                    )
                )
            })
            .unwrap_or(hypotheses.len());
        hypotheses.insert(insert_idx, db_hyp);
    }

    if !cache_engine_issues.is_empty() {
        let mut ev: Vec<String> = Vec::new();
        for iss in &cache_engine_issues {
            let name = iss["name"].as_str().unwrap_or("cache");
            let eng = iss["engine"].as_str().unwrap_or("cache");
            let mut parts = Vec::new();
            if let Some(v) = iss["evicted_keys_per_sec_peak"].as_f64() {
                if v >= 1.0 {
                    parts.push(format!("evictions={v:.1}/s"));
                }
            }
            if let Some(v) = iss["hit_ratio_min"].as_f64() {
                if v < 0.80 {
                    parts.push(format!("hit_ratio_min={:.1}%", v * 100.0));
                }
            }
            if let Some(v) = iss["memory_used_ratio_peak"].as_f64() {
                if v >= 0.85 {
                    parts.push(format!("memory_used={:.1}%", v * 100.0));
                }
            }
            if let Some(v) = iss["mem_fragmentation_ratio_peak"].as_f64() {
                if v >= 2.0 {
                    parts.push(format!("mem_frag={v:.2}x"));
                }
            }
            if let Some(v) = iss["blocked_clients_peak"].as_f64() {
                if v >= 1.0 {
                    parts.push(format!("blocked_clients={v:.0}"));
                }
            }
            if let Some(v) = iss["connected_clients_ratio_peak"].as_f64() {
                if v >= 0.85 {
                    parts.push(format!("clients_ratio={:.1}%", v * 100.0));
                }
            }
            ev.push(format!("{name}({eng}): {}", parts.join(", ")));
        }
        let cache_hyp = json!({
            "code": "CACHE_ENGINE_BOTTLENECK",
            "confidence": "high",
            "summary": i18n::hyp_cache_engine_summary(&cache_engine_issues, lang),
            "supporting_evidence": ev,
            "missing_evidence": [],
        });
        let insert_idx = hypotheses
            .iter()
            .position(|h| {
                !matches!(
                    h["code"].as_str(),
                    Some(
                        "GENERATOR_BOTTLENECK"
                            | "MOCK_DEPENDENCY_SATURATED"
                            | "DEPENDENCY_BOTTLENECK"
                            | "DB_ENGINE_BOTTLENECK"
                    )
                )
            })
            .unwrap_or(hypotheses.len());
        hypotheses.insert(insert_idx, cache_hyp);
    }

    if !mq_engine_issues.is_empty() {
        let mut ev: Vec<String> = Vec::new();
        for iss in &mq_engine_issues {
            let name = iss["name"].as_str().unwrap_or("mq");
            let eng = iss["engine"].as_str().unwrap_or("mq");
            let mut parts = Vec::new();
            if let Some(v) = iss["consumer_lag_delta"].as_f64() {
                if v >= 100.0 {
                    parts.push(format!("lag_delta=+{v:.0}"));
                }
            }
            if let Some(v) = iss["consumer_lag_peak"].as_f64() {
                if v >= 1000.0 {
                    parts.push(format!("lag_peak={v:.0}"));
                }
            }
            if let Some(v) = iss["partition_skew_ratio_peak"].as_f64() {
                if v >= 3.0 {
                    parts.push(format!("partition_skew={v:.1}x"));
                }
            }
            if let Some(v) = iss["unacked_messages_peak"].as_f64() {
                if v >= 500.0 {
                    parts.push(format!("unacked={v:.0}"));
                }
            }
            if let Some(v) = iss["broker_issues_peak"].as_f64() {
                if v >= 1.0 {
                    parts.push(format!("broker_issues={v:.1}"));
                }
            }
            ev.push(format!("{name}({eng}): {}", parts.join(", ")));
        }
        let mq_hyp = json!({
            "code": "MQ_ENGINE_BOTTLENECK",
            "confidence": "high",
            "summary": i18n::hyp_mq_engine_summary(&mq_engine_issues, lang),
            "supporting_evidence": ev,
            "missing_evidence": [],
        });
        let insert_idx = hypotheses
            .iter()
            .position(|h| {
                !matches!(
                    h["code"].as_str(),
                    Some(
                        "GENERATOR_BOTTLENECK"
                            | "MOCK_DEPENDENCY_SATURATED"
                            | "DEPENDENCY_BOTTLENECK"
                            | "DB_ENGINE_BOTTLENECK"
                            | "CACHE_ENGINE_BOTTLENECK"
                    )
                )
            })
            .unwrap_or(hypotheses.len());
        hypotheses.insert(insert_idx, mq_hyp);
    }

    if !middleware_profile_issues.is_empty() {
        let mut ev: Vec<String> = Vec::new();
        for iss in &middleware_profile_issues {
            let name = iss["name"].as_str().unwrap_or("middleware");
            let eng = iss["engine"].as_str().unwrap_or("custom");
            let parts: Vec<String> = iss["signals"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter(|s| s["breached"].as_bool() == Some(true))
                        .map(|s| {
                            format!(
                                "{}={}",
                                s["name"].as_str().unwrap_or("signal"),
                                crate::signal_profiles::format_signal_value(s)
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            ev.push(format!("{name}({eng}): {}", parts.join(", ")));
        }
        let mw_hyp = json!({
            "code": "MIDDLEWARE_ENGINE_BOTTLENECK",
            "confidence": "high",
            "summary": i18n::hyp_signal_profile_summary("middleware", &middleware_profile_issues, lang),
            "supporting_evidence": ev,
            "missing_evidence": [],
        });
        let insert_idx = hypotheses
            .iter()
            .position(|h| {
                !matches!(
                    h["code"].as_str(),
                    Some(
                        "GENERATOR_BOTTLENECK"
                            | "MOCK_DEPENDENCY_SATURATED"
                            | "DEPENDENCY_BOTTLENECK"
                            | "DB_ENGINE_BOTTLENECK"
                            | "CACHE_ENGINE_BOTTLENECK"
                            | "MQ_ENGINE_BOTTLENECK"
                    )
                )
            })
            .unwrap_or(hypotheses.len());
        hypotheses.insert(insert_idx, mw_hyp);
    }

    if !gateway_profile_issues.is_empty() {
        let mut ev: Vec<String> = Vec::new();
        for iss in &gateway_profile_issues {
            let name = iss["name"].as_str().unwrap_or("gateway");
            let eng = iss["engine"].as_str().unwrap_or("gateway");
            let parts: Vec<String> = iss["signals"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter(|s| s["breached"].as_bool() == Some(true))
                        .map(|s| {
                            format!(
                                "{}={}",
                                s["name"].as_str().unwrap_or("signal"),
                                crate::signal_profiles::format_signal_value(s)
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            ev.push(format!("{name}({eng}): {}", parts.join(", ")));
        }
        let gw_hyp = json!({
            "code": "GATEWAY_ENGINE_BOTTLENECK",
            "confidence": "high",
            "summary": i18n::hyp_signal_profile_summary("gateway", &gateway_profile_issues, lang),
            "supporting_evidence": ev,
            "missing_evidence": [],
        });
        let insert_idx = hypotheses
            .iter()
            .position(|h| {
                !matches!(
                    h["code"].as_str(),
                    Some(
                        "GENERATOR_BOTTLENECK"
                            | "MOCK_DEPENDENCY_SATURATED"
                            | "DEPENDENCY_BOTTLENECK"
                    )
                )
            })
            .unwrap_or(hypotheses.len());
        hypotheses.insert(insert_idx, gw_hyp);
    }

    if !runtime_profile_issues.is_empty() {
        let mut ev: Vec<String> = Vec::new();
        for iss in &runtime_profile_issues {
            let eng = iss["engine"].as_str().unwrap_or("runtime");
            let parts: Vec<String> = iss["signals"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter(|s| s["breached"].as_bool() == Some(true))
                        .map(|s| {
                            format!(
                                "{}={}",
                                s["name"].as_str().unwrap_or("signal"),
                                crate::signal_profiles::format_signal_value(s)
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            ev.push(format!("{eng}: {}", parts.join(", ")));
        }
        let rt_hyp = json!({
            "code": "RUNTIME_BOTTLENECK",
            "confidence": "high",
            "summary": i18n::hyp_signal_profile_summary("runtime", &runtime_profile_issues, lang),
            "supporting_evidence": ev,
            "missing_evidence": [],
        });
        let insert_idx = hypotheses
            .iter()
            .position(|h| {
                !matches!(
                    h["code"].as_str(),
                    Some(
                        "GENERATOR_BOTTLENECK"
                            | "MOCK_DEPENDENCY_SATURATED"
                            | "DEPENDENCY_BOTTLENECK"
                            | "GATEWAY_ENGINE_BOTTLENECK"
                    )
                )
            })
            .unwrap_or(hypotheses.len());
        hypotheses.insert(insert_idx, rt_hyp);
    }

    let profile_hotspot_dominant = profile_summary
        .as_ref()
        .and_then(|p| p.get("dominant_hotspot"))
        .is_some_and(|v| v.is_object())
        && (service_saturated || pod_throttled || breached)
        && !trace_span_dominant
        && db_engine_issues.is_empty()
        && cache_engine_issues.is_empty()
        && mq_engine_issues.is_empty()
        && middleware_profile_issues.is_empty();

    if profile_hotspot_dominant {
        if let Some(top_fns) = profile_summary
            .as_ref()
            .and_then(|p| p["top_functions"].as_array())
        {
            let ev: Vec<String> = top_fns
                .iter()
                .take(5)
                .filter_map(|f| {
                    let name = f["function"].as_str()?;
                    let s = f["self_pct"].as_f64().unwrap_or(0.0) * 100.0;
                    let c = f["cum_pct"].as_f64().unwrap_or(0.0) * 100.0;
                    Some(format!("{name}: self={s:.1}%, cum={c:.1}%"))
                })
                .collect();
            let prof_hyp = json!({
                "code": "CPU_PROFILE_HOTSPOT",
                "confidence": "high",
                "summary": i18n::hyp_cpu_profile_summary(top_fns, lang),
                "supporting_evidence": ev,
                "missing_evidence": [],
            });
            let insert_idx = hypotheses
                .iter()
                .position(|h| {
                    !matches!(
                        h["code"].as_str(),
                        Some(
                            "GENERATOR_BOTTLENECK"
                                | "MOCK_DEPENDENCY_SATURATED"
                                | "DEPENDENCY_BOTTLENECK"
                                | "GATEWAY_ENGINE_BOTTLENECK"
                        )
                    )
                })
                .unwrap_or(hypotheses.len());
            hypotheses.insert(insert_idx, prof_hyp);
        }
    }

    if breached
        && !trace_span_dominant
        && !profile_hotspot_dominant
        && degraded_deps.is_empty()
        && db_engine_issues.is_empty()
        && cache_engine_issues.is_empty()
        && mq_engine_issues.is_empty()
        && middleware_profile_issues.is_empty()
        && gateway_profile_issues.is_empty()
        && runtime_profile_issues.is_empty()
        && !service_saturated
        && !pod_throttled
        && !node_saturated
        && !hikari_blocked
        && !gc_stalled
        && !jvm_locked
        && !ingress_queued
        && !generator_saturated
        && !misrouting_failed
        && !cleanup_failed
        && !residue_detected
        && !terminal_breached
        && !drain_incomplete
    {
        if ttfb_dominant && runtime_ruled_out && pod_status != "suspect" {
            hypotheses.push(json!({
                "code": "EXTERNAL_IO_OR_DOWNSTREAM_RPC_BOTTLENECK",
                "confidence": "high",
                "summary": i18n::hyp_summary("EXTERNAL_IO_OR_DOWNSTREAM_RPC_BOTTLENECK", lang),
                "supporting_evidence": [
                    format!("ttfb_p95_ms={} (server_avg_ms={})", fmt_opt_str(&json!(ttfb_p95_ms)), fmt_opt_str(&json!(server_http_avg_ms))),
                    format!("hikaricp_active_ratio={}, pending={}", fmt_opt_str(&json!(hikari_active_ratio)), fmt_opt_str(&json!(hikari_pending))),
                    format!("jvm_gc_pause={}, blocked={}, waiting={}", fmt_opt_str(&json!(gc_pause_peak)), fmt_opt_str(&json!(threads_blocked)), fmt_opt_str(&json!(threads_waiting))),
                ],
                "missing_evidence": [i18n::hyp_missing_evidence("downstream_tracing", lang)],
            }));
        } else if ttfb_dominant && pod_status == "cleared" {
            let conf = if net_status == "cleared" && node_status == "cleared" {
                "high"
            } else {
                "medium"
            };
            hypotheses.push(json!({
                "code": "NON_CPU_TTFB_BOTTLENECK",
                "confidence": conf,
                "summary": i18n::hyp_summary("NON_CPU_TTFB_BOTTLENECK", lang),
                "supporting_evidence": [
                    format!("ttfb_p95_ms={} (share={})", fmt_opt_str(&json!(ttfb_p95_ms)), fmt_opt_str(&json!(ttfb_share))),
                    format!("service_cpu_peak_ratio={}", fmt_opt_str(&json!(service_cpu_ratio))),
                    format!("cpu_throttling_peak={}", fmt_opt_str(&json!(throttle_peak))),
                    format!("host_node_cpu_peak={}", fmt_opt_str(&json!(node_cpu_peak))),
                ],
                "missing_evidence": if !missing_caps.is_empty() {
                    vec![i18n::hyp_missing_caps(&missing_caps, lang)]
                } else {
                    vec![i18n::hyp_missing_evidence("app_slow_logs", lang).to_string()]
                },
            }));
        } else {
            let missing_ev = if !missing_caps.is_empty() {
                vec![i18n::hyp_missing_caps(&missing_caps, lang)]
            } else if deps_doc.is_none() {
                vec![
                    i18n::hyp_missing_evidence("dep_window", lang).to_string(),
                    i18n::hyp_missing_evidence("app_err_queue", lang).to_string(),
                ]
            } else {
                vec![i18n::hyp_missing_evidence("app_err_lock", lang).to_string()]
            };
            hypotheses.push(json!({
                "code": "INTERNAL_CONTENTION_OR_LOGIC_DEFECT",
                "confidence": if deps_doc.is_none() { "low" } else { "medium" },
                "summary": i18n::hyp_summary("INTERNAL_CONTENTION_OR_LOGIC_DEFECT", lang),
                "supporting_evidence": [
                    format!("http_error_rate={}", fmt_opt_str(&round_val(http_error_rate, 4))),
                    format!("business_request_success_rate={}", fmt_opt_str(&round_val(biz_req_rate, 4))),
                    format!("p95_latency_ms={}", fmt_opt_str(&json!(p95_ms))),
                ],
                "missing_evidence": missing_ev,
            }));
        }
    }

    // Unified framework-agnostic Parameter & Mechanism Tuning Levers (6 universal archetypes)
    let mut tuning_recommendations: Vec<Value> = Vec::new();
    // 0. Queue Scheduling & Fairness lever (highest priority when FIFO overtaking / starvation is detected)
    if let Some((ref summary_txt, ref af)) = async_fairness_starvation {
        tuning_recommendations.push(json!({
            "category": "queue_scheduling",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("queue_scheduling", lang),
            "summary": summary_txt,
            "suggested_value": Value::Null,
            "evidence": [
                format!("step={}", af["step"].as_str().unwrap_or("async")),
                format!(
                    "overtaken_timed_out={}/{}",
                    af["overtaken_timed_out"].as_u64().unwrap_or(0),
                    af["eligible_timed_out"].as_u64().unwrap_or(0)
                ),
                format!("ok_overtake_ratio={}", fmt_opt_str(&af["ok_overtake_ratio"])),
            ],
            "guardrails": i18n::tuning_guardrails("queue_scheduling", "", lang),
            "typical_knobs": i18n::tuning_knobs("queue_scheduling", lang),
        }));
    }
    // 1. Concurrency / Worker Pool lever
    if async_fairness_starvation.is_none() {
        if let Some(ws) = async_worker_sizing.as_ref() {
            let st = ws["status"].as_str().unwrap_or("healthy");
            if st == "underprovisioned" {
                let rec_r = ws["recommended_per_replica"].as_i64().unwrap_or(1);
                let min_r = ws["recommended_min_per_replica"].as_i64().unwrap_or(rec_r);
                let max_r = ws["recommended_max_per_replica"].as_i64().unwrap_or(rec_r);
                let rec_tot = ws["recommended_total"].as_i64().unwrap_or(rec_r);
                let reps = ws["replicas"].as_i64().unwrap_or(1);
                let lim = ws["limiting_resource"].as_str().unwrap_or("unobserved");
                let hr_sum = ws["headroom_summary"].as_str().unwrap_or("");
                tuning_recommendations.push(json!({
                "category": "concurrency_sizing",
                "priority": "high",
                "direction": "increase",
                "title": i18n::tuning_category_label("concurrency_sizing", lang),
                "summary": ws["summary"].clone(),
                "suggested_value": {
                    "per_replica": rec_r,
                    "range_per_replica": [min_r, max_r],
                    "total": rec_tot,
                    "replicas": reps,
                    "unit": "concurrency_slots",
                },
                "evidence": [
                    format!("observed_inflight_per_replica={}", fmt_opt_str(&ws["observed_inflight_per_replica"])),
                    format!("queue_amplification_ratio={}", fmt_opt_str(&ws["queue_amplification_ratio"])),
                    format!("headroom={hr_sum}"),
                ],
                "guardrails": i18n::tuning_guardrails("async_worker_concurrency", lim, lang),
                "typical_knobs": i18n::tuning_knobs("async_worker_concurrency", lang),
            }));
            } else if st == "resource_constrained" {
                let lim = ws["limiting_resource"].as_str().unwrap_or("unobserved");
                let hr_sum = ws["headroom_summary"].as_str().unwrap_or("");
                tuning_recommendations.push(json!({
                "category": "concurrency_sizing",
                "priority": "high",
                "direction": "hold",
                "title": i18n::tuning_category_label("concurrency_sizing", lang),
                "summary": ws["summary"].clone(),
                "suggested_value": Value::Null,
                "evidence": [
                    format!("observed_inflight_per_replica={}", fmt_opt_str(&ws["observed_inflight_per_replica"])),
                    format!("limiting_resource={lim}"),
                    format!("headroom={hr_sum}"),
                ],
                "guardrails": i18n::tuning_guardrails("async_worker_hold", lim, lang),
                "typical_knobs": i18n::tuning_knobs("async_worker_concurrency", lang),
            }));
            }
        }
    }
    // 2. Batching, Fan-Out & Caching lever (from distributed trace breakdown)
    if let Some((op, kind, avg_calls, tot_ms, share, n_plus_one)) = dominant_trace_span.as_ref() {
        tuning_recommendations.push(json!({
            "category": "batching_and_caching",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("batching_and_caching", lang),
            "summary": i18n::retest_trace_span_reason(
                op, kind, *avg_calls, *tot_ms, *share, *n_plus_one, lang
            ),
            "suggested_value": {
                "operation": op,
                "avg_calls_per_trace": round_val(Some(*avg_calls), 2),
                "share_of_trace_avg": round_val(Some(*share), 4),
                "total_ms_per_trace_avg": round_val(Some(*tot_ms), 1),
            },
            "evidence": [
                format!("operation={op}"),
                format!("avg_calls_per_trace={avg_calls:.1}"),
                format!("share_of_trace={:.1}%", share * 100.0),
            ],
            "guardrails": i18n::tuning_guardrails("batching_and_caching", "", lang),
            "typical_knobs": i18n::tuning_knobs("batching_and_caching", lang),
        }));
    }
    // 3. Connection Pool & Keep-Alive lever
    let degraded_db_name: Option<String> = degraded_deps
        .iter()
        .find(|d| d["kind"].as_str() == Some("db"))
        .and_then(|d| d["name"].as_str())
        .map(String::from);
    if hikari_blocked || hikari_active_ratio.is_some_and(|r| r >= 0.80) {
        let hr_txt = hikari_active_ratio
            .map(|r| format!("{:.0}%", r * 100.0))
            .unwrap_or_else(|| "—".into());
        let pend_txt = hikari_pending
            .map(|p| format!("{p:.0}"))
            .unwrap_or_else(|| "0".into());
        let summary_txt = if let Some(ref db_n) = degraded_db_name {
            i18n::tuning_db_pool_with_dep_summary(db_n, &hr_txt, &pend_txt, lang)
        } else if hikari_blocked {
            i18n::hyp_summary("CONNECTION_POOL_EXHAUSTION", lang).to_string()
        } else {
            i18n::tuning_db_pool_high_active_summary(&hr_txt, lang)
        };
        let direction = if degraded_db_name.is_some() {
            "hold"
        } else {
            "optimize"
        };
        tuning_recommendations.push(json!({
            "category": "connection_pool",
            "priority": "high",
            "direction": direction,
            "title": i18n::tuning_category_label("connection_pool", lang),
            "summary": summary_txt,
            "suggested_value": Value::Null,
            "evidence": [
                format!("db_pool_active_ratio_peak={hr_txt}"),
                format!("db_pool_pending_peak={pend_txt}"),
            ],
            "guardrails": i18n::tuning_guardrails("db_connection_pool", "db_pool", lang),
            "typical_knobs": i18n::tuning_knobs("db_connection_pool", lang),
        }));
    }
    // 3b. Dependency container quota / throttling lever (e.g. MySQL / Redis Pod CFS throttled)
    for d in &degraded_deps {
        let thr = d["cpu_throttling_peak"].as_f64();
        let cpu_r = d["cpu_limit_ratio_peak"].as_f64();
        let mem_r = d["memory_limit_ratio_peak"].as_f64();
        if thr.is_some_and(|t| t >= 0.15)
            || cpu_r.is_some_and(|c| c >= 0.80)
            || mem_r.is_some_and(|m| m >= 0.85)
        {
            let dname = d["name"].as_str().unwrap_or("dependency");
            let dkind = d["kind"].as_str().unwrap_or("db");
            let thr_s = thr
                .map(|t| format!("{:.1}%", t * 100.0))
                .unwrap_or_else(|| "—".into());
            let cpu_s = cpu_r
                .map(|c| format!("{:.1}%", c * 100.0))
                .unwrap_or_else(|| "—".into());
            let mem_s = mem_r
                .map(|m| format!("{:.1}%", m * 100.0))
                .unwrap_or_else(|| "—".into());
            tuning_recommendations.push(json!({
                "category": "runtime_and_quota",
                "priority": "high",
                "direction": "optimize",
                "title": i18n::tuning_category_label("runtime_and_quota", lang),
                "summary": i18n::tuning_dep_quota_summary(dname, dkind, &cpu_s, &thr_s, &mem_s, lang),
                "suggested_value": Value::Null,
                "evidence": [
                    format!("dependency={dname}({dkind})"),
                    format!("cpu_limit_ratio_peak={cpu_s}"),
                    format!("cpu_throttling_peak={thr_s}"),
                ],
                "guardrails": i18n::tuning_dep_quota_guardrail(dname, lang),
                "typical_knobs": i18n::tuning_dep_quota_knobs(lang),
            }));
        }
    }
    if connect_tls_share.is_some_and(|s| s >= 0.25)
        && (connect_tls_p95_ms.is_some_and(|ms| ms >= 20.0) || p95_ms.is_some_and(|ms| ms >= 50.0))
    {
        tuning_recommendations.push(json!({
            "category": "connection_pool",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("connection_pool", lang),
            "summary": i18n::hyp_summary("NETWORK_OR_TLS_BOTTLENECK", lang),
            "suggested_value": Value::Null,
            "evidence": [
                format!("connect_tls_p95_ms={}", fmt_opt_str(&json!(connect_tls_p95_ms))),
                format!("connect_tls_share={:.1}%", connect_tls_share.unwrap_or(0.0) * 100.0),
            ],
            "guardrails": i18n::tuning_guardrails("http_keepalive_pool", "", lang),
            "typical_knobs": i18n::tuning_knobs("http_keepalive_pool", lang),
        }));
    }
    // 4. Gateway Queue & Timeouts lever
    if ingress_queued {
        tuning_recommendations.push(json!({
            "category": "gateway_and_timeout",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("gateway_and_timeout", lang),
            "summary": i18n::hyp_summary("INGRESS_OR_GATEWAY_QUEUEING", lang),
            "suggested_value": Value::Null,
            "evidence": [
                format!("client_ttfb_p95_ms={}", fmt_opt_str(&json!(ttfb_p95_ms))),
                format!("server_http_avg_ms_peak={}", fmt_opt_str(&json!(server_http_avg_ms))),
            ],
            "guardrails": i18n::tuning_guardrails("gateway_and_timeout", "", lang),
            "typical_knobs": i18n::tuning_knobs("gateway_and_timeout", lang),
        }));
    }
    // 4b. Database Engine & Query Plan lever (generic across MySQL, PostgreSQL, etc.)
    if !db_engine_issues.is_empty() {
        let mut ev = Vec::new();
        for iss in &db_engine_issues {
            let name = iss["name"].as_str().unwrap_or("db");
            let eng = iss["engine"].as_str().unwrap_or("db");
            let syms: Vec<&str> = iss["symptoms"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            ev.push(format!("{name}({eng}): {}", syms.join("+")));
        }
        if let Some(ref sql) = top_db_sql_span {
            ev.push(format!("slow_sql={sql}"));
        }
        tuning_recommendations.push(json!({
            "category": "database_engine",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("database_engine", lang),
            "summary": i18n::hyp_db_engine_summary(&db_engine_issues, top_db_sql_span.as_deref(), lang),
            "suggested_value": Value::Null,
            "evidence": ev,
            "guardrails": i18n::tuning_db_engine_guardrail(top_db_sql_span.as_deref(), lang),
            "typical_knobs": i18n::tuning_knobs("db_engine_and_query", lang),
        }));
    }

    // 4c. Cache Engine lever (Redis / Valkey)
    if !cache_engine_issues.is_empty() {
        let ev: Vec<String> = cache_engine_issues
            .iter()
            .map(|iss| {
                let name = iss["name"].as_str().unwrap_or("cache");
                let eng = iss["engine"].as_str().unwrap_or("cache");
                let syms: Vec<&str> = iss["symptoms"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                    .unwrap_or_default();
                format!("{name}({eng}): {}", syms.join("+"))
            })
            .collect();
        tuning_recommendations.push(json!({
            "category": "cache_engine",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("cache_engine", lang),
            "summary": i18n::hyp_cache_engine_summary(&cache_engine_issues, lang),
            "suggested_value": Value::Null,
            "evidence": ev,
            "guardrails": i18n::tuning_cache_engine_guardrail(lang),
            "typical_knobs": i18n::tuning_knobs("cache_engine_tuning", lang),
        }));
    }

    // 4d. Message Queue Engine lever (Kafka / RabbitMQ / RocketMQ)
    if !mq_engine_issues.is_empty() {
        let ev: Vec<String> = mq_engine_issues
            .iter()
            .map(|iss| {
                let name = iss["name"].as_str().unwrap_or("mq");
                let eng = iss["engine"].as_str().unwrap_or("mq");
                let syms: Vec<&str> = iss["symptoms"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                    .unwrap_or_default();
                format!("{name}({eng}): {}", syms.join("+"))
            })
            .collect();
        tuning_recommendations.push(json!({
            "category": "mq_engine",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("mq_engine", lang),
            "summary": i18n::hyp_mq_engine_summary(&mq_engine_issues, lang),
            "suggested_value": Value::Null,
            "evidence": ev,
            "guardrails": i18n::tuning_mq_engine_guardrail(lang),
            "typical_knobs": i18n::tuning_knobs("mq_engine_tuning", lang),
        }));
    }

    // 4e. Declarative Middleware Profile lever (Elasticsearch / MongoDB / Memcached / custom)
    if !middleware_profile_issues.is_empty() {
        let ev: Vec<String> = middleware_profile_issues
            .iter()
            .map(|iss| {
                let name = iss["name"].as_str().unwrap_or("middleware");
                let eng = iss["engine"].as_str().unwrap_or("custom");
                let syms: Vec<&str> = iss["breached_signals"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                    .unwrap_or_default();
                format!("{name}({eng}): {}", syms.join("+"))
            })
            .collect();
        let knobs = middleware_profile_issues
            .iter()
            .filter_map(|iss| iss["typical_knobs"].as_str())
            .map(str::trim)
            .find(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| i18n::tuning_knobs("middleware_engine_tuning", lang).to_string());
        tuning_recommendations.push(json!({
            "category": "middleware_engine",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("middleware_engine", lang),
            "summary": i18n::hyp_signal_profile_summary("middleware", &middleware_profile_issues, lang),
            "suggested_value": Value::Null,
            "evidence": ev,
            "guardrails": i18n::tuning_middleware_profile_guardrail(lang),
            "typical_knobs": knobs,
        }));
    }

    // 4f. Declarative Gateway Profile lever (NGINX Ingress / Envoy / custom)
    if !gateway_profile_issues.is_empty() {
        let ev: Vec<String> = gateway_profile_issues
            .iter()
            .map(|iss| {
                let name = iss["name"].as_str().unwrap_or("gateway");
                let eng = iss["engine"].as_str().unwrap_or("gateway");
                let syms: Vec<&str> = iss["breached_signals"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                    .unwrap_or_default();
                format!("{name}({eng}): {}", syms.join("+"))
            })
            .collect();
        let knobs = gateway_profile_issues
            .iter()
            .filter_map(|iss| iss["typical_knobs"].as_str())
            .map(str::trim)
            .find(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| i18n::tuning_knobs("gateway_and_timeout", lang).to_string());
        tuning_recommendations.push(json!({
            "category": "gateway_and_timeout",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("gateway_and_timeout", lang),
            "summary": i18n::hyp_signal_profile_summary("gateway", &gateway_profile_issues, lang),
            "suggested_value": Value::Null,
            "evidence": ev,
            "guardrails": i18n::tuning_guardrails("gateway_and_timeout", "", lang),
            "typical_knobs": knobs,
        }));
    }

    // 4g. Declarative Multi-Language Runtime Profile lever (Go / Node.js / Python / Rust / .NET / custom)
    if !runtime_profile_issues.is_empty() {
        let ev: Vec<String> = runtime_profile_issues
            .iter()
            .map(|iss| {
                let eng = iss["engine"].as_str().unwrap_or("runtime");
                let syms: Vec<&str> = iss["breached_signals"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                    .unwrap_or_default();
                format!("{eng}: {}", syms.join("+"))
            })
            .collect();
        let knobs = runtime_profile_issues
            .iter()
            .filter_map(|iss| iss["typical_knobs"].as_str())
            .map(str::trim)
            .find(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| i18n::tuning_knobs("jvm_gc_tuning", lang).to_string());
        tuning_recommendations.push(json!({
            "category": "runtime_and_quota",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("runtime_and_quota", lang),
            "summary": i18n::hyp_signal_profile_summary("runtime", &runtime_profile_issues, lang),
            "suggested_value": Value::Null,
            "evidence": ev,
            "guardrails": i18n::tuning_guardrails("jvm_gc_tuning", "", lang),
            "typical_knobs": knobs,
        }));
    }

    // 4h. Read-Only CPU Profile Hotspot lever (pprof / Pyroscope / folded stacks)
    if profile_hotspot_dominant {
        if let Some(top_fns) = profile_summary
            .as_ref()
            .and_then(|p| p["top_functions"].as_array())
        {
            let ev: Vec<String> = top_fns
                .iter()
                .take(3)
                .filter_map(|f| {
                    let name = f["function"].as_str()?;
                    let s = f["self_pct"].as_f64().unwrap_or(0.0) * 100.0;
                    Some(format!("{name} ({s:.1}% self)"))
                })
                .collect();
            tuning_recommendations.push(json!({
                "category": "runtime_and_quota",
                "priority": "high",
                "direction": "optimize",
                "title": i18n::tuning_category_label("runtime_and_quota", lang),
                "summary": i18n::hyp_cpu_profile_summary(top_fns, lang),
                "suggested_value": Value::Null,
                "evidence": ev,
                "guardrails": i18n::tuning_guardrails("container_capacity_quota", "cpu", lang),
                "typical_knobs": i18n::tuning_knobs("container_capacity_quota", lang),
            }));
        }
    }

    // 5. Container Quota & Runtime lever
    if service_saturated {
        tuning_recommendations.push(json!({
            "category": "runtime_and_quota",
            "priority": "high",
            "direction": "increase",
            "title": i18n::tuning_category_label("runtime_and_quota", lang),
            "summary": i18n::hyp_summary("SERVICE_RESOURCE_SATURATION", lang),
            "suggested_value": Value::Null,
            "evidence": [
                format!("cpu_limit_ratio_peak={}", fmt_opt_str(&round_val(service_cpu_ratio, 4))),
                format!("memory_limit_ratio_peak={}", fmt_opt_str(&round_val(service_mem_ratio, 4))),
                format!("oom_detected={oom_detected}"),
            ],
            "guardrails": i18n::tuning_guardrails("container_capacity_quota", "cpu", lang),
            "typical_knobs": i18n::tuning_knobs("container_capacity_quota", lang),
        }));
    } else if pod_throttled {
        tuning_recommendations.push(json!({
            "category": "runtime_and_quota",
            "priority": "medium",
            "direction": "increase",
            "title": i18n::tuning_category_label("runtime_and_quota", lang),
            "summary": i18n::hyp_summary("CONTAINER_CPU_THROTTLING", lang),
            "suggested_value": Value::Null,
            "evidence": [
                format!("cpu_throttling_peak={:.1}%", throttle_peak.unwrap_or(0.0) * 100.0),
                format!("cpu_limit_ratio_peak={}", fmt_opt_str(&round_val(service_cpu_ratio, 4))),
            ],
            "guardrails": i18n::tuning_guardrails("cpu_cfs_quota", "cpu", lang),
            "typical_knobs": i18n::tuning_knobs("cpu_cfs_quota", lang),
        }));
    }
    if gc_stalled {
        tuning_recommendations.push(json!({
            "category": "runtime_and_quota",
            "priority": "high",
            "direction": "optimize",
            "title": i18n::tuning_category_label("runtime_and_quota", lang),
            "summary": i18n::hyp_summary("JVM_GC_STALL", lang),
            "suggested_value": Value::Null,
            "evidence": [
                format!("gc_pause_ratio_peak={:.1}%", gc_pause_peak.unwrap_or(0.0) * 100.0),
            ],
            "guardrails": i18n::tuning_guardrails("jvm_gc_tuning", "memory", lang),
            "typical_knobs": i18n::tuning_knobs("jvm_gc_tuning", lang),
        }));
    }

    // Retest plan
    if mock_dep_saturated {
        let mocks: Vec<String> = degraded_mock_deps
            .iter()
            .map(|d| d["name"].as_str().unwrap_or("mock").to_string())
            .collect();
        retest_plan.push(json!({
            "action": "relieve_mock_dependency_fixture",
            "reason": i18n::retest_reason("relieve_mock_dependency_fixture", lang),
            "parameters": {
                "saturated_mocks": mocks,
            },
        }));
    }
    if let Some((op, kind, avg_calls, tot_ms, share, n_plus_one)) = dominant_trace_span.as_ref() {
        retest_plan.push(json!({
            "action": "optimize_dominant_trace_span",
            "reason": i18n::retest_trace_span_reason(
                op,
                kind,
                *avg_calls,
                *tot_ms,
                *share,
                *n_plus_one,
                lang,
            ),
            "parameters": {
                "operation": op,
                "kind": kind,
                "avg_calls_per_trace": round_val(Some(*avg_calls), 2),
                "total_ms_per_trace_avg": round_val(Some(*tot_ms), 1),
            },
        }));
    }
    if let Some((ref summary_txt, ref af)) = async_fairness_starvation {
        retest_plan.push(json!({
            "action": "fix_async_queue_fairness",
            "reason": summary_txt,
            "parameters": {
                "step": af["step"].clone(),
                "overtaken_timed_out": af["overtaken_timed_out"].clone(),
                "eligible_timed_out": af["eligible_timed_out"].clone(),
                "timed_out_overtaken_ratio": af["timed_out_overtaken_ratio"].clone(),
                "ok_overtake_ratio": af["ok_overtake_ratio"].clone(),
            },
        }));
    } else if let Some(ws) = async_worker_sizing
        .as_ref()
        .filter(|v| v["status"].as_str() == Some("underprovisioned"))
    {
        let rec_r = ws["recommended_per_replica"].as_i64().unwrap_or(1);
        let min_r = ws["recommended_min_per_replica"].as_i64().unwrap_or(rec_r);
        let max_r = ws["recommended_max_per_replica"].as_i64().unwrap_or(rec_r);
        let rec_tot = ws["recommended_total"].as_i64().unwrap_or(rec_r);
        let reps = ws["replicas"].as_i64().unwrap_or(1);
        let lim = ws["limiting_resource"].as_str().unwrap_or("unobserved");
        let hr_sum = ws["headroom_summary"].as_str().unwrap_or("");
        retest_plan.push(json!({
            "action": "tune_async_worker_concurrency",
            "reason": i18n::retest_worker_concurrency_reason(
                rec_r, min_r, max_r, rec_tot, reps, lim, hr_sum, lang,
            ),
            "parameters": {
                "recommended_per_replica": rec_r,
                "recommended_min_per_replica": min_r,
                "recommended_max_per_replica": max_r,
                "recommended_total": rec_tot,
                "replicas": reps,
                "observed_inflight_per_replica": ws["observed_inflight_per_replica"].clone(),
                "queue_amplification_ratio": ws["queue_amplification_ratio"].clone(),
                "limiting_resource": lim,
            },
        }));
    }
    if concurrency_capped {
        retest_plan.push(json!({
            "action": "raise_max_concurrency_and_replan",
            "reason": i18n::retest_reason("raise_max_concurrency_and_replan", lang),
            "parameters": {
                "keep_iterations_per_second": planned_ips,
                "current_max_concurrency": max_concurrency,
                "requires_l1_1_review": true,
            },
        }));
    }
    if generator_saturated {
        retest_plan.push(json!({
            "action": "relieve_load_generator_headroom",
            "reason": i18n::retest_reason("relieve_load_generator_headroom", lang),
            "parameters": {
                "observed_cpu_ratio": round_val(gen_cpu_peak, 4),
                "observed_memory_ratio": round_val(gen_mem_peak, 4),
            },
        }));
    }
    if arrival_shortfall || arrival_unstable {
        retest_plan.push(json!({
            "action": "verify_steady_arrival_pacing",
            "reason": i18n::retest_reason("verify_steady_arrival_pacing", lang),
            "parameters": {
                "planned_rps": planned_rps,
                "steady_rps": round_val(steady_rps, 3),
            },
        }));
    }
    if gaps.contains("service_unobserved") || gaps.contains("service_snapshot_only") {
        retest_plan.push(json!({
            "action": "collect_service_range_metrics",
            "reason": i18n::retest_reason("collect_service_range_metrics", lang),
            "parameters": {
                "target": execution["target"],
                "min_service_points": criteria["min_service_points"],
            },
        }));
    }
    if gaps.contains("service_coarse_sampling") || gaps.contains("service_metrics_gap") {
        retest_plan.push(json!({
            "action": "increase_service_sampling_coverage",
            "reason": i18n::retest_reason("increase_service_sampling_coverage", lang),
            "parameters": {"min_service_points": criteria["min_service_points"]},
        }));
    }
    if gaps.contains("dependencies_unobserved") && !trace_span_dominant {
        retest_plan.push(json!({
            "action": "attach_dependency_series",
            "reason": i18n::retest_reason("attach_dependency_series", lang),
            "parameters": {"required_fields": ["name", "kind", "mode", "series"]},
        }));
    }
    if business_breached {
        let async_terminal_only = is_l2 && biz_fail_reqs == 0 && biz_fail_iters > 0;
        let act_code = if async_terminal_only {
            "inspect_async_terminal_failures"
        } else {
            "inspect_business_assertion_failures"
        };
        retest_plan.push(json!({
            "action": act_code,
            "reason": i18n::retest_reason(act_code, lang),
            "parameters": {
                "business_failed_requests": biz_fail_reqs,
                "business_failed_iterations": biz_fail_iters,
            },
        }));
    }
    if verdict == "verified_lower_bound" {
        retest_plan.push(json!({
            "action": "step_up_next_load_tier",
            "reason": i18n::retest_reason("step_up_next_load_tier", lang),
            "parameters": {
                "verified_rps": round_val(steady_rps, 3),
                "fixed_conditions": {
                    "target": execution["target"],
                    "scenario": execution["scenario"],
                    "replicas": service_facts.get("replica_count").cloned().unwrap_or(Value::Null),
                },
            },
        }));
    }
    if retest_plan.is_empty() {
        retest_plan.push(json!({
            "action": "rerun_complete_steady_window",
            "reason": i18n::retest_reason("rerun_complete_steady_window", lang),
            "parameters": {"min_steady_seconds": criteria["min_steady_seconds"]},
        }));
    }

    // Capacity lower bound
    let scenario_str = execution["scenario"].as_str().unwrap_or("");
    let capacity_lower_bound = if verdict == "verified_lower_bound" {
        let mut boundaries = vec![i18n::bound_scope_msg(is_l3, is_l2, scenario_str, lang)];
        if !l2_mock_domains.is_empty() {
            boundaries.push(i18n::bound_boundary(
                "l2_mock",
                &l2_mock_domains.join(", "),
                lang,
            ));
        }
        if !l3_mock_services.is_empty() {
            boundaries.push(i18n::bound_boundary(
                "l3_mock",
                &l3_mock_services.join(", "),
                lang,
            ));
        }
        if !l3_env_diffs.is_empty() {
            boundaries.push(i18n::bound_boundary(
                "l3_diffs",
                &l3_env_diffs.join(i18n::clause_sep(lang)),
                lang,
            ));
        }
        if criteria["max_p95_latency_ms"].is_null() {
            boundaries.push(i18n::bound_boundary("no_p95_cap", "", lang));
        }
        if gaps.contains("dependencies_unobserved") {
            boundaries.push(i18n::bound_boundary("deps_unobs", "", lang));
        }
        if gaps.contains("dependency_mocked") {
            boundaries.push(i18n::bound_boundary("deps_mocked", "", lang));
        }
        if gaps.contains("recovery_window_unobserved") {
            boundaries.push(i18n::bound_boundary("no_recovery", "", lang));
        }
        json!({
            "iterations_per_second": round_val(steady_ips, 3),
            "requests_per_second": round_val(steady_rps, 3),
            "business_ok_requests_per_second": round_val(steady_biz_ok_rps, 3),
            "p95_latency_ms": p95_ms,
            "scenario": execution["scenario"],
            "target": execution["target"],
            "conditions": {
                "planned_rps": planned_rps,
                "max_concurrency": max_concurrency,
                "steady_duration_seconds": steady_window["duration_seconds"],
                "replica_count": service_facts.get("replica_count").cloned().unwrap_or(Value::Null),
                "service_step_seconds": service_facts.get("range").and_then(|r| r.get("step_seconds")).cloned().unwrap_or(Value::Null),
            },
            "boundaries": boundaries,
        })
    } else {
        Value::Null
    };

    // Assemble planned block
    let mut planned_obj = Map::new();
    planned_obj.insert("iterations_per_second".into(), json!(planned_ips));
    planned_obj.insert("requests_per_iteration".into(), json!(reqs_per_iter));
    planned_obj.insert("requests_per_second".into(), json!(planned_rps));
    planned_obj.insert("duration_seconds".into(), json!(planned_duration));
    planned_obj.insert("iterations".into(), json!(planned_iterations));
    planned_obj.insert("requests".into(), json!(planned_requests));
    planned_obj.insert("max_concurrency".into(), json!(max_concurrency));
    if is_l2 {
        planned_obj.insert("level".into(), json!(exec_level));
    }
    if is_l3 {
        if let Some(ca) = chain_analysis.as_ref() {
            let cs: Vec<Value> = ca["services"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|s| json!({"name": s["name"], "mode": s["mode"]}))
                        .collect()
                })
                .unwrap_or_default();
            planned_obj.insert("chain_services".into(), Value::Array(cs));
        }
    }
    if execution.get("selection").and_then(|v| v.as_str()) == Some("weighted") {
        planned_obj.insert("selection".into(), json!("weighted"));
        let mut sw = Map::new();
        if let Some(steps) = execution.get("steps").and_then(|v| v.as_array()) {
            for s in steps {
                if let (Some(n), Some(w)) =
                    (s.get("name").and_then(|v| v.as_str()), s.get("weight"))
                {
                    sw.insert(n.to_string(), w.clone());
                }
            }
        }
        planned_obj.insert("step_weights".into(), Value::Object(sw));
    }

    let mut facts = Map::new();
    facts.insert("execution_status".into(), json!(exec_status));
    facts.insert(
        "execution_reason".into(),
        execution.get("reason").cloned().unwrap_or(Value::Null),
    );
    facts.insert("planned".into(), Value::Object(planned_obj));
    facts.insert(
        "arrival".into(),
        json!({
            "actual_requests": actual_requests,
            "completed_iterations": completed_iterations,
            "dropped_iterations": dropped_iterations,
            "dropped_iteration_ratio": round_val(Some(dropped_ratio), 4),
            "steady_requests": steady_requests,
            "steady_iterations": steady_iterations,
            "steady_rps": round_val(steady_rps, 3),
            "steady_ips": round_val(steady_ips, 3),
            "arrival_ratio": round_val(arrival_ratio, 4),
            "severe_under_bucket_ratio": round_val(severe_under_bucket_ratio, 4),
            "peak_vus": peak_vus,
            "vu_utilization": round_val(vu_utilization, 4),
        }),
    );
    facts.insert(
        "http".into(),
        json!({
            "observed_requests": actual_requests,
            "failed_requests": http_failed,
            "error_rate": round_val(http_error_rate, 4),
            "success_rate": round_val(http_success_rate, 4),
        }),
    );
    facts.insert(
        "business".into(),
        json!({
            "ok_requests": biz_ok_reqs,
            "failed_requests": biz_fail_reqs,
            "request_success_rate": round_val(biz_req_rate, 4),
            "ok_iterations": biz_ok_iters,
            "failed_iterations": biz_fail_iters,
            "iteration_success_rate": round_val(biz_iter_rate, 4),
            "steady_ok_rps": round_val(steady_biz_ok_rps, 3),
        }),
    );
    facts.insert("latency_ms".into(), latency_ms);
    facts.insert(
        "timing_breakdown_ms".into(),
        timing_breakdown.unwrap_or(Value::Null),
    );
    facts.insert("timing_shares".into(), timing_shares);
    facts.insert("by_step".into(), Value::Array(by_step));
    if let Some(by_wl) = summary
        .and_then(|s| s.get("by_workload"))
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
    {
        facts.insert("by_workload".into(), Value::Array(by_wl.clone()));
    }
    if let Some(by_ph) = summary
        .and_then(|s| s.get("by_phase"))
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
    {
        facts.insert("by_phase".into(), Value::Array(by_ph.clone()));
    }
    if let Some(err_bd) = summary
        .and_then(|s| s.get("error_breakdown"))
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
    {
        facts.insert("error_breakdown".into(), Value::Array(err_bd.clone()));
    }
    if let Some(wu) = execution.get("warmup").filter(|v| v.is_object()) {
        facts.insert("warmup".into(), wu.clone());
    } else if let Some(hint) = detect_cold_start_hint(buckets) {
        facts.insert("cold_start_hint".into(), hint);
    }
    facts.insert(
        "generator".into(),
        json!({
            "headroom_source": hr_source,
            "headroom_samples": hr_samples.len(),
            "cpu_ratio_peak": round_val(gen_cpu_peak, 4),
            "memory_ratio_peak": round_val(gen_mem_peak, 4),
        }),
    );
    facts.insert("service".into(), service_facts);
    facts.insert("dependencies".into(), deps_facts);
    facts.insert("recovery".into(), recovery_facts);
    if let Some(wl) = write_lifecycle {
        facts.insert("write_lifecycle".into(), wl);
    }
    if let Some(ca) = chain_analysis {
        facts.insert("chain_analysis".into(), ca);
    }
    if let Some(ps) = profile_summary {
        facts.insert("profile".into(), ps);
    }
    if let Some(tb) = trace_breakdown {
        facts.insert("trace_breakdown".into(), tb);
    }
    if !merged_runtime_params.is_empty() {
        facts.insert("runtime_params".into(), json!(merged_runtime_params));
    }

    let sorted_gaps: Vec<String> = gaps.into_iter().collect();

    Ok(json!({
        "schema": 1,
        "level": exec_level,
        "run": execution.get("run").cloned().unwrap_or(Value::Null),
        "target": execution["target"],
        "scenario": execution["scenario"],
        "verdict": verdict,
        "criteria": criteria,
        "windows": {
            "load": {
                "started_unix": load_start,
                "ended_unix": load_end,
                "started_at": utc_iso(load_start),
                "ended_at": utc_iso(load_end),
                "actual_duration_seconds": round_val(actual_duration, 3),
            },
            "steady": steady_window,
            "service_range": service_doc.as_ref().and_then(|s| s.get("range")).cloned().unwrap_or(Value::Null),
            "dependencies_range": deps_doc.as_ref().and_then(|d| d.get("range")).cloned().unwrap_or(Value::Null),
            "clock_skew_tolerance_seconds": criteria["clock_skew_tolerance_seconds"],
        },
        "facts": Value::Object(facts),
        "gaps": sorted_gaps,
        "layer_audit": layer_audit,
        "counterexamples": counterexamples,
        "hypotheses": hypotheses,
        "tuning_recommendations": tuning_recommendations,
        "capacity_lower_bound": capacity_lower_bound,
        "retest_plan": retest_plan,
    }))
}

pub fn diagnosis_markdown(result: &Value) -> String {
    diagnosis_markdown_lang(result, Lang::En)
}

fn detect_cold_start_hint(buckets: &[Value]) -> Option<Value> {
    let mut valid_p95: Vec<f64> = Vec::new();
    for b in buckets {
        let reqs = b["requests"].as_u64().unwrap_or(0);
        if reqs < 2 {
            continue;
        }
        if let Some(p95) = b.pointer("/latency_ms/p95").and_then(|v| v.as_f64()) {
            if p95.is_finite() && p95 > 0.0 {
                valid_p95.push(p95);
            }
        }
    }
    if valid_p95.len() < 6 {
        return None;
    }
    let split = (valid_p95.len() / 5).max(1);
    let opening_p95 = valid_p95[..split].iter().copied().fold(0.0_f64, f64::max);
    let mut steady: Vec<f64> = valid_p95[split..].to_vec();
    steady.sort_by(|a, b| a.total_cmp(b));
    let steady_p95 = steady[steady.len() / 2];
    if opening_p95 >= 20.0 && steady_p95 > 0.0 && (opening_p95 / steady_p95) >= 2.0 {
        let ratio = opening_p95 / steady_p95;
        return Some(json!({
            "detected": true,
            "opening_p95_ms": (opening_p95 * 100.0).round() / 100.0,
            "steady_p95_ms": (steady_p95 * 100.0).round() / 100.0,
            "ratio": (ratio * 100.0).round() / 100.0,
        }));
    }
    None
}

pub fn diagnosis_markdown_lang(result: &Value, lang: Lang) -> String {
    let target = &result["target"];
    let facts = &result["facts"];
    let planned = &facts["planned"];
    let arrival = &facts["arrival"];
    let http = &facts["http"];
    let business = &facts["business"];
    let latency = &facts["latency_ms"];
    let bound = &result["capacity_lower_bound"];

    let biz_ok = business["ok_requests"].as_i64().unwrap_or(0);
    let biz_tot = biz_ok + business["failed_requests"].as_i64().unwrap_or(0);

    let diag_level = planned
        .get("level")
        .and_then(|v| v.as_str())
        .or_else(|| result.get("level").and_then(|v| v.as_str()))
        .map(|s| {
            if matches!(s, "L1" | "L2" | "L3") {
                s
            } else {
                "L1"
            }
        })
        .unwrap_or("L1");

    let mut lines = vec![
        i18n::diag_md_title(diag_level, lang),
        String::new(),
        format!("- verdict: `{}`", result["verdict"].as_str().unwrap_or("")),
        format!("- run: `{}`", result["run"].as_str().unwrap_or("unknown")),
        format!(
            "- target: `{} / {} / {}`",
            target["service"].as_str().unwrap_or(""),
            target["environment"].as_str().unwrap_or(""),
            target["revision"].as_str().unwrap_or(""),
        ),
        format!(
            "- scenario: `{}`",
            result["scenario"].as_str().unwrap_or("")
        ),
        String::new(),
        i18n::diag_md_str("h_accounting", lang).to_string(),
        String::new(),
        i18n::diag_md_lines(
            "planned",
            &fmt_opt_str(&planned["requests_per_second"]),
            &fmt_opt_str(&planned["iterations_per_second"]),
            &fmt_opt_str(&planned["duration_seconds"]),
            &fmt_opt_str(&planned["max_concurrency"]),
            "",
            "",
            lang,
        ),
        i18n::diag_md_lines(
            "arrival",
            &fmt_opt_str(&arrival["steady_rps"]),
            &fmt_opt_str(&arrival["arrival_ratio"]),
            &fmt_opt_str(&arrival["actual_requests"]),
            &fmt_opt_str(&arrival["dropped_iterations"]),
            &fmt_opt_str(&arrival["peak_vus"]),
            "",
            lang,
        ),
        i18n::diag_md_lines(
            "http",
            &fmt_opt_str(&http["success_rate"]),
            &fmt_opt_str(&http["failed_requests"]),
            "",
            "",
            "",
            "",
            lang,
        ),
        i18n::diag_md_lines(
            "biz",
            &fmt_opt_str(&business["request_success_rate"]),
            &biz_ok.to_string(),
            &biz_tot.to_string(),
            &fmt_opt_str(&business["iteration_success_rate"]),
            "",
            "",
            lang,
        ),
        i18n::diag_md_lines(
            "lat",
            &fmt_opt_str(&latency["p50"]),
            &fmt_opt_str(&latency["p95"]),
            &fmt_opt_str(&latency["p99"]),
            &fmt_opt_str(&latency["max"]),
            &fmt_opt_str(&latency["observed"]),
            "",
            lang,
        ),
        String::new(),
        i18n::diag_md_str("h_bound", lang).to_string(),
        String::new(),
    ];

    if bound.is_null() {
        lines.push(i18n::diag_md_str("bound_none", lang).into());
    } else {
        lines.push(i18n::diag_md_lines(
            "bound",
            &fmt_opt_str(&bound["requests_per_second"]),
            &fmt_opt_str(&bound["business_ok_requests_per_second"]),
            &fmt_opt_str(&bound["p95_latency_ms"]),
            "",
            "",
            "",
            lang,
        ));
        if let Some(bs) = bound["boundaries"].as_array() {
            for b in bs {
                if let Some(s) = b.as_str() {
                    lines.push(i18n::diag_md_lines("boundary", s, "", "", "", "", "", lang));
                }
            }
        }
    }

    if let Some(wl) = facts.get("write_lifecycle").filter(|v| v.is_object()) {
        lines.push(String::new());
        lines.push(i18n::diag_md_str("h_l2", lang).into());
        lines.push(String::new());
        let sub_ok = wl["submit_ok"].as_i64().unwrap_or(0);
        let sub_fl = wl["submit_failed"].as_i64().unwrap_or(0);
        let trm_ok = wl["terminal_ok"].as_i64().unwrap_or(0);
        let trm_fl = wl["terminal_failed"].as_i64().unwrap_or(0);
        lines.push(i18n::diag_md_lines(
            "l2_sub",
            &fmt_opt_str(&wl["submit_success_rate"]),
            &sub_ok.to_string(),
            &(sub_ok + sub_fl).to_string(),
            &fmt_opt_str(&wl["submit_latency_ms"]["p95"]),
            "",
            "",
            lang,
        ));
        lines.push(i18n::diag_md_lines(
            "l2_term",
            &fmt_opt_str(&wl["terminal_success_rate"]),
            &trm_ok.to_string(),
            &(trm_ok + trm_fl).to_string(),
            &fmt_opt_str(&wl["completion_latency_ms"]["p95"]),
            "",
            "",
            lang,
        ));
        let probe = &wl["misrouting_probe"];
        let drain = &wl["drain"];
        let cln = &wl["cleanup"];
        let res = &wl["residue_check"];
        let res_str = format!(
            "passed={} (remaining={})",
            fmt_opt_str(&res["passed"]),
            fmt_opt_str(&res["remaining"]),
        );
        lines.push(i18n::diag_md_lines(
            "l2_gates",
            &fmt_opt_str(&probe["passed"]),
            &fmt_opt_str(&probe["status"]),
            &fmt_opt_str(&drain["drained_cleanly"]),
            &fmt_opt_str(&cln["passed"]),
            &fmt_opt_str(&cln["status"]),
            &res_str,
            lang,
        ));
        if let Some(af) = wl
            .get("async_fairness")
            .filter(|v| v.get("starvation_suspected").and_then(|b| b.as_bool()) == Some(true))
        {
            lines.push(i18n::diag_md_lines(
                "l2_fairness",
                af["step"].as_str().unwrap_or("async"),
                af["summary"].as_str().unwrap_or(""),
                "",
                "",
                "",
                "",
                lang,
            ));
        }
        if let Some(ws) = wl.get("worker_concurrency").filter(|v| v.is_object()) {
            lines.push(i18n::diag_md_lines(
                "l2_worker",
                ws["status"].as_str().unwrap_or(""),
                ws["summary"].as_str().unwrap_or(""),
                "",
                "",
                "",
                "",
                lang,
            ));
        }
        if let Some(iso) = wl.get("isolation_dependencies").and_then(|v| v.as_object()) {
            if !iso.is_empty() {
                let mut pairs: Vec<String> = iso
                    .iter()
                    .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or("")))
                    .collect();
                pairs.sort();
                lines.push(i18n::diag_md_lines(
                    "l2_iso",
                    &pairs.join(", "),
                    "",
                    "",
                    "",
                    "",
                    "",
                    lang,
                ));
            }
        }
    }

    if let Some(ca) = facts.get("chain_analysis").filter(|v| v.is_object()) {
        lines.push(String::new());
        lines.push(i18n::diag_md_str("h_l3", lang).into());
        lines.push(String::new());
        let resil = &ca["resilience"];
        lines.push(i18n::diag_md_lines(
            "l3_tr",
            &ca["total_traces"].as_i64().unwrap_or(0).to_string(),
            &ca["completed_traces"].as_i64().unwrap_or(0).to_string(),
            &ca["failed_traces"].as_i64().unwrap_or(0).to_string(),
            &fmt_opt_str(&ca["e2e_latency_ms"]["p95"]),
            "",
            "",
            lang,
        ));
        lines.push(i18n::diag_md_lines(
            "l3_resil",
            &resil["total_retries"].as_i64().unwrap_or(0).to_string(),
            &resil["duplicate_deliveries"]
                .as_i64()
                .unwrap_or(0)
                .to_string(),
            &resil["consumer_restarts"].as_i64().unwrap_or(0).to_string(),
            &resil["late_callbacks_rejected"]
                .as_i64()
                .unwrap_or(0)
                .to_string(),
            &resil["marker_missing_rejected"]
                .as_i64()
                .unwrap_or(0)
                .to_string(),
            "",
            lang,
        ));
        if let Some(hops) = ca["hops"].as_array() {
            for hop in hops {
                let sh = match hop["share_of_e2e"].as_f64() {
                    Some(v) => format!("{:.1}%", v * 100.0),
                    None => "—".into(),
                };
                let tail = format!(
                    "{}ms ({sh}), errors {}",
                    fmt_opt_str(&hop["p95_ms"]),
                    hop["error_count"].as_i64().unwrap_or(0),
                );
                lines.push(i18n::diag_md_lines(
                    "l3_hop",
                    hop["service"].as_str().unwrap_or(""),
                    hop["kind"].as_str().unwrap_or(""),
                    hop["mode"].as_str().unwrap_or(""),
                    &hop["observed_hops"].as_i64().unwrap_or(0).to_string(),
                    &fmt_opt_str(&hop["p50_ms"]),
                    &tail,
                    lang,
                ));
            }
        }
        if let Some(diffs) = ca["environment_diffs"].as_array() {
            let ds: Vec<&str> = diffs.iter().filter_map(|v| v.as_str()).collect();
            if !ds.is_empty() {
                lines.push(i18n::diag_md_lines(
                    "l3_diffs",
                    &ds.join(i18n::clause_sep(lang)),
                    "",
                    "",
                    "",
                    "",
                    "",
                    lang,
                ));
            }
        }
    }

    lines.push(String::new());
    lines.push(i18n::diag_md_str("h_layers", lang).into());
    lines.push(String::new());
    if let Some(la) = result["layer_audit"].as_array() {
        for item in la {
            lines.push(format!(
                "- `{}` (`{}`): {} [{}]",
                item["layer"].as_str().unwrap_or(""),
                item["status"].as_str().unwrap_or(""),
                item["summary"].as_str().unwrap_or(""),
                item["evidence"].as_str().unwrap_or(""),
            ));
        }
    }

    if let Some(wu) = facts.get("warmup").filter(|v| v.is_object()) {
        let converged = wu["converged"].as_bool().unwrap_or(false);
        let actual_s = wu["actual_seconds"].as_f64().unwrap_or(0.0);
        let reqs = wu["warmup_requests"].as_u64().unwrap_or(0);
        lines.push(String::new());
        lines.push(i18n::diag_warmup_md_line(converged, actual_s, reqs, lang));
    } else if let Some(cs) = facts.get("cold_start_hint").filter(|v| v.is_object()) {
        if cs["detected"].as_bool() == Some(true) {
            let open_ms = cs["opening_p95_ms"].as_f64().unwrap_or(0.0);
            let steady_ms = cs["steady_p95_ms"].as_f64().unwrap_or(0.0);
            let ratio = cs["ratio"].as_f64().unwrap_or(0.0);
            lines.push(String::new());
            lines.push(i18n::diag_cold_start_md_line(
                open_ms, steady_ms, ratio, lang,
            ));
        }
    }

    if let Some(err_bd) = facts.get("error_breakdown").and_then(|v| v.as_array()) {
        if !err_bd.is_empty() {
            lines.push(String::new());
            lines.push(i18n::diag_md_str("h_errors", lang).into());
            lines.push(String::new());
            for item in err_bd.iter().take(10) {
                let code = item["code"].as_str().unwrap_or("error");
                let count = item["count"].as_u64().unwrap_or(0);
                let sample = item["sample"].as_str().unwrap_or("");
                if sample.is_empty() {
                    lines.push(format!("- `{code}` × {count}"));
                } else {
                    lines.push(format!("- `{code}` × {count}: {sample}"));
                }
            }
        }
    }

    if let Some(by_step) = facts.get("by_step").and_then(|v| v.as_array()) {
        if by_step.len() >= 2 {
            lines.push(String::new());
            lines.push(i18n::diag_md_str("h_steps", lang).into());
            lines.push(String::new());
            for st in by_step {
                let share_txt = match st["request_share"].as_f64() {
                    Some(v) => format!("{:.1}%", v * 100.0),
                    None => "—".into(),
                };
                let biz_txt = match st["business_request_success_rate"].as_f64() {
                    Some(v) => format!("{:.1}%", v * 100.0),
                    None => "—".into(),
                };
                let st_lat = &st["latency_ms"];
                let lat_tail = format!(
                    "P50={}ms, P95={}ms, P99={}ms",
                    fmt_opt_str(&st_lat["p50"]),
                    fmt_opt_str(&st_lat["p95"]),
                    fmt_opt_str(&st_lat["p99"]),
                );
                lines.push(i18n::diag_md_lines(
                    "step",
                    st["name"].as_str().unwrap_or(""),
                    &st["requests"].as_i64().unwrap_or(0).to_string(),
                    &share_txt,
                    &biz_txt,
                    &st["http_failed"].as_i64().unwrap_or(0).to_string(),
                    &lat_tail,
                    lang,
                ));
            }
        }
    }

    if let Some(tb) = facts.get("trace_breakdown").filter(|v| v.is_object()) {
        let top_spans = tb["top_spans"].as_array();
        let slow_trs = tb["slow_traces"].as_array();
        let has_spans = top_spans.is_some_and(|a| !a.is_empty());
        let has_slow = slow_trs.is_some_and(|a| !a.is_empty());
        if has_spans || has_slow {
            lines.push(String::new());
            lines.push(i18n::diag_md_str("h_traces", lang).into());
            lines.push(String::new());
            if has_spans {
                for sp in top_spans.unwrap().iter().take(10) {
                    let sh = sp["share_of_trace_avg"]
                        .as_f64()
                        .map(|v| format!("{:.1}%", v * 100.0))
                        .unwrap_or_else(|| "—".into());
                    let n1 = sp["n_plus_one_suspect"].as_bool().unwrap_or(false);
                    lines.push(i18n::diag_md_trace_span_line(
                        sp["operation"].as_str().unwrap_or(""),
                        i18n::trace_kind_label(sp["kind"].as_str().unwrap_or("internal"), lang),
                        &fmt_opt_str(&sp["avg_calls_per_trace"]),
                        &fmt_opt_str(&sp["p95_ms"]),
                        &fmt_opt_str(&sp["total_ms_per_trace_avg"]),
                        &sh,
                        n1,
                        lang,
                    ));
                }
            } else if has_slow {
                for tr in slow_trs.unwrap().iter().take(5) {
                    lines.push(i18n::diag_md_slow_trace_line(
                        tr["trace_id"].as_str().unwrap_or(""),
                        tr["step"].as_str().unwrap_or(""),
                        &fmt_opt_str(&tr["duration_ms"]),
                        &fmt_opt_str(&tr["ttfb_ms"]),
                        lang,
                    ));
                }
            }
        }
    }

    lines.push(String::new());
    lines.push(i18n::diag_md_str("h_ce", lang).into());
    lines.push(String::new());
    if let Some(ces) = result["counterexamples"].as_array() {
        if ces.is_empty() {
            lines.push(i18n::diag_md_str("ce_none", lang).into());
        } else {
            for item in ces {
                lines.push(format!(
                    "- `{}` ({}): {}",
                    item["code"].as_str().unwrap_or(""),
                    item["severity"].as_str().unwrap_or(""),
                    item["message"].as_str().unwrap_or(""),
                ));
            }
        }
    }
    if let Some(gs) = result["gaps"].as_array() {
        let g_strs: Vec<&str> = gs.iter().filter_map(|v| v.as_str()).collect();
        if !g_strs.is_empty() {
            lines.push(format!("- gaps: {}", g_strs.join(", ")));
        }
    }

    lines.push(String::new());
    lines.push(i18n::diag_md_str("h_hyps", lang).into());
    lines.push(String::new());
    if let Some(hyps) = result["hypotheses"].as_array() {
        if hyps.is_empty() {
            lines.push(i18n::diag_md_str("hyps_none", lang).into());
        } else {
            for item in hyps {
                lines.push(i18n::diag_md_lines(
                    "hyp",
                    item["code"].as_str().unwrap_or(""),
                    item["confidence"].as_str().unwrap_or(""),
                    item["summary"].as_str().unwrap_or(""),
                    "",
                    "",
                    "",
                    lang,
                ));
            }
        }
    }

    if let Some(rp_obj) = facts.get("runtime_params").and_then(|v| v.as_object()) {
        if !rp_obj.is_empty() {
            lines.push(String::new());
            lines.push(i18n::diag_md_params_heading(lang).into());
            lines.push(String::new());
            for (k, v) in rp_obj {
                lines.push(format!("- `{k}` = `{}`", v.as_str().unwrap_or("")));
            }
        }
    }

    if let Some(tunings) = result
        .get("tuning_recommendations")
        .and_then(|v| v.as_array())
    {
        if !tunings.is_empty() {
            lines.push(String::new());
            lines.push(i18n::diag_md_tuning_heading(lang).into());
            lines.push(String::new());
            for item in tunings {
                lines.push(format!(
                    "- **{}** (`{}` · `{}`): {} | {}: {}",
                    item["title"].as_str().unwrap_or(""),
                    item["category"].as_str().unwrap_or(""),
                    item["direction"].as_str().unwrap_or(""),
                    item["summary"].as_str().unwrap_or(""),
                    i18n::rpt("tuning_guard_lbl", lang),
                    item["guardrails"].as_str().unwrap_or(""),
                ));
            }
        }
    }

    lines.push(String::new());
    lines.push(i18n::diag_md_str("h_retest", lang).into());
    lines.push(String::new());
    if let Some(rp) = result["retest_plan"].as_array() {
        for item in rp {
            lines.push(format!(
                "- `{}`: {}",
                item["action"].as_str().unwrap_or(""),
                item["reason"].as_str().unwrap_or(""),
            ));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}
