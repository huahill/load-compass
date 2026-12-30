//! Pure offline L1.5 six-dimension comparability gate and cross-run regression engine.

use crate::i18n::{self, Lang};
use clap::ValueEnum;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

const VALID_VERDICTS: [&str; 4] = [
    "verified_lower_bound",
    "threshold_breached",
    "invalid_measurement",
    "inconclusive",
];

const SAMPLING_BLOCKING_GAPS: [&str; 5] = [
    "service_metrics_gap",
    "service_coarse_sampling",
    "service_snapshot_only",
    "service_window_mismatch",
    "service_unobserved",
];

pub const DELTA_KEYS: [&str; 8] = [
    "steady_rps",
    "business_request_success_rate",
    "business_iteration_success_rate",
    "http_error_rate",
    "p95_latency_ms",
    "p99_latency_ms",
    "service_cpu_peak_cores",
    "service_memory_peak_mib",
];

#[derive(Debug, Clone)]
pub struct RegressionInputError(pub String);

impl fmt::Display for RegressionInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RegressionInputError {}

pub type Result<T> = std::result::Result<T, RegressionInputError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(RegressionInputError(msg.into()))
}

fn short_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$").unwrap())
}

fn read_json_obj(path: &Path, label: &str) -> Result<Map<String, Value>> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| RegressionInputError(format!("{label} must be a regular local JSON file")))?;
    if !meta.file_type().is_file() {
        return fail(format!("{label} must be a regular local JSON file"));
    }
    let text = fs::read_to_string(path)
        .map_err(|_| RegressionInputError(format!("unable to parse {label}")))?;
    let val: Value = serde_json::from_str(&text)
        .map_err(|_| RegressionInputError(format!("unable to parse {label}")))?;
    match val {
        Value::Object(map) => Ok(map),
        _ => fail(format!("{label} must be a JSON object")),
    }
}

fn finite(val: &Value, label: &str, minimum: f64) -> Result<f64> {
    let Some(n) = val.as_f64() else {
        return fail(format!("{label} must be a finite number"));
    };
    if !n.is_finite() || n < minimum || n > 1e30 {
        return fail(format!("{label} is out of range"));
    }
    Ok(n)
}

fn ratio(val: &Value, label: &str) -> Result<f64> {
    let parsed = finite(val, label, 0.0)?;
    if parsed > 1.0 {
        return fail(format!("{label} must be between 0 and 1"));
    }
    Ok(parsed)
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

pub fn default_regression_criteria() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("schema".into(), json!(1));
    m.insert("max_arrival_drift_ratio".into(), json!(0.05));
    m.insert("max_data_scale_drift_ratio".into(), json!(0.05));
    m.insert("max_business_success_drop".into(), json!(0.0));
    m.insert("max_http_error_rate_increase".into(), json!(0.0));
    m.insert("max_p95_latency_increase_ratio".into(), json!(0.10));
    m.insert("min_latency_delta_ms".into(), json!(5.0));
    m.insert("max_cpu_increase_ratio".into(), json!(0.15));
    m.insert("min_cpu_delta_cores".into(), json!(0.05));
    m.insert("max_memory_increase_ratio".into(), json!(0.15));
    m.insert("min_memory_delta_mib".into(), json!(16.0));
    m
}

pub fn load_diagnosis(path: &Path) -> Result<Value> {
    let raw = read_json_obj(path, "diagnosis")?;
    let lvl_ok = matches!(
        raw.get("level").and_then(|v| v.as_str()),
        Some("L1" | "L2" | "L3" | "L1.4")
    );
    if raw.get("schema").and_then(|v| v.as_i64()) != Some(1) || !lvl_ok {
        return fail("diagnosis must be a schema 1 document (L1/L2/L3)");
    }
    let Some(target) = raw.get("target").and_then(|v| v.as_object()) else {
        return fail("diagnosis target is invalid");
    };
    if target.len() != 3
        || !target.contains_key("service")
        || !target.contains_key("environment")
        || !target.contains_key("revision")
    {
        return fail("diagnosis target is invalid");
    }
    for key in ["service", "environment", "revision"] {
        short_id(&target[key], &format!("diagnosis.target.{key}"))?;
    }
    short_id(
        raw.get("scenario").unwrap_or(&Value::Null),
        "diagnosis.scenario",
    )?;
    let verdict = raw.get("verdict").and_then(|v| v.as_str()).unwrap_or("");
    if !VALID_VERDICTS.contains(&verdict) {
        return fail("diagnosis verdict is invalid");
    }
    let Some(facts) = raw.get("facts").and_then(|v| v.as_object()) else {
        return fail("diagnosis facts block is missing");
    };
    for block in [
        "planned",
        "arrival",
        "http",
        "business",
        "latency_ms",
        "service",
        "dependencies",
        "recovery",
    ] {
        if !facts.get(block).is_some_and(|v| v.is_object()) {
            return fail(format!("diagnosis.facts.{block} is missing"));
        }
    }
    for key in ["windows", "criteria"] {
        if !raw.get(key).is_some_and(|v| v.is_object()) {
            return fail(format!("diagnosis.{key} is missing"));
        }
    }
    for key in ["gaps", "counterexamples", "hypotheses", "retest_plan"] {
        if !raw.get(key).is_some_and(|v| v.is_array()) {
            return fail(format!("diagnosis.{key} must be a list"));
        }
    }
    Ok(Value::Object(raw))
}

pub fn load_metrics_optional(path: &Path) -> Result<Value> {
    let raw = read_json_obj(path, "metrics")?;
    if raw.get("schema").and_then(|v| v.as_i64()) != Some(1) {
        return fail("metrics must be a schema 1 document with buckets");
    }
    let Some(buckets) = raw.get("buckets").and_then(|v| v.as_array()) else {
        return fail("metrics must be a schema 1 document with buckets");
    };
    for b in buckets {
        if !b.is_object() || b.get("ts").and_then(|v| v.as_i64()).is_none() {
            return fail("metrics bucket is invalid");
        }
    }
    Ok(Value::Object(raw))
}

pub fn load_run_meta(path: &Path) -> Result<Value> {
    let raw = read_json_obj(path, "run metadata")?;
    for k in raw.keys() {
        if !matches!(k.as_str(), "schema" | "data_scale" | "notes") {
            return fail("run metadata contains unknown fields");
        }
    }
    if raw.get("schema").and_then(|v| v.as_i64()) != Some(1) {
        return fail("run metadata schema must be 1");
    }
    let mut data_scale = Value::Null;
    if let Some(scale_val) = raw.get("data_scale").filter(|v| !v.is_null()) {
        let Some(scale) = scale_val.as_object() else {
            return fail("data_scale must be an object");
        };
        for k in scale.keys() {
            if !matches!(k.as_str(), "dataset" | "records" | "approx_mib") {
                return fail("data_scale contains unknown fields");
            }
        }
        let dataset = short_id(
            scale.get("dataset").unwrap_or(&Value::Null),
            "data_scale.dataset",
        )?;
        let Some(records) = scale.get("records").and_then(|v| v.as_i64()) else {
            return fail("data_scale.records must be a positive integer");
        };
        if records <= 0 {
            return fail("data_scale.records must be a positive integer");
        }
        let approx_mib = match scale.get("approx_mib") {
            None | Some(Value::Null) => Value::Null,
            Some(v) => {
                let m = finite(v, "data_scale.approx_mib", 0.0)?;
                if m <= 0.0 {
                    return fail("data_scale.approx_mib must be positive");
                }
                json!(m)
            }
        };
        data_scale = json!({
            "dataset": dataset,
            "records": records,
            "approx_mib": approx_mib,
        });
    }
    let mut notes = Value::Null;
    if let Some(n_val) = raw.get("notes").filter(|v| !v.is_null()) {
        let Some(s) = n_val.as_str() else {
            return fail("notes must be a short string");
        };
        if s.len() > 200 {
            return fail("notes must be a short string");
        }
        let low = s.to_lowercase();
        for tok in ["http://", "https://", "bearer ", "password", "secret"] {
            if low.contains(tok) {
                return fail("notes must not contain URLs or credential text");
            }
        }
        notes = json!(s.trim());
    }
    Ok(json!({
        "schema": 1,
        "data_scale": data_scale,
        "notes": notes,
    }))
}

pub fn load_regression_criteria(path: Option<&Path>) -> Result<Value> {
    let mut merged = default_regression_criteria();
    let Some(p) = path else {
        return Ok(Value::Object(merged));
    };
    let raw = read_json_obj(p, "regression criteria")?;
    for k in raw.keys() {
        if !merged.contains_key(k) {
            return fail("regression criteria contains unknown fields");
        }
    }
    if let Some(s) = raw.get("schema") {
        if s.as_i64() != Some(1) {
            return fail("regression criteria schema must be 1");
        }
    }
    for (k, v) in raw {
        merged.insert(k, v);
    }
    merged.insert("schema".into(), json!(1));
    for key in [
        "max_arrival_drift_ratio",
        "max_data_scale_drift_ratio",
        "max_business_success_drop",
        "max_http_error_rate_increase",
    ] {
        let r = ratio(&merged[key], key)?;
        merged.insert(key.into(), json!(r));
    }
    for key in [
        "max_p95_latency_increase_ratio",
        "min_latency_delta_ms",
        "max_cpu_increase_ratio",
        "min_cpu_delta_cores",
        "max_memory_increase_ratio",
        "min_memory_delta_mib",
    ] {
        let f = finite(&merged[key], key, 0.0)?;
        merged.insert(key.into(), json!(f));
    }
    Ok(Value::Object(merged))
}

fn record_finding(
    bucket: &mut Vec<Value>,
    dim_findings: &mut Vec<Value>,
    dimension: &str,
    code: &str,
    message: impl Into<String>,
    baseline: Value,
    candidate: Value,
) {
    let item = json!({
        "dimension": dimension,
        "code": code,
        "message": message.into(),
        "baseline": baseline,
        "candidate": candidate,
    });
    bucket.push(item.clone());
    dim_findings.push(item);
}

fn metric_delta(base_val: Option<f64>, cand_val: Option<f64>, unit: &str) -> Value {
    let mut delta = None;
    let mut ratio_change = None;
    if let (Some(b), Some(c)) = (base_val, cand_val) {
        delta = round_f64(Some(c - b), 4);
        if b > 0.0 {
            ratio_change = round_f64(Some((c - b) / b), 4);
        }
    }
    json!({
        "baseline": round_f64(base_val, 4),
        "candidate": round_f64(cand_val, 4),
        "delta": delta,
        "ratio_change": ratio_change,
        "unit": unit,
        "status": "not_evaluated",
    })
}

fn service_metric_value(doc: &Value, metric: &str, field: &str) -> Option<f64> {
    doc["facts"]["service"]
        .get("metrics")?
        .get(metric)?
        .get(field)?
        .as_f64()
}

fn dep_signature(doc: &Value) -> (String, Vec<(String, String, String)>) {
    let deps = &doc["facts"]["dependencies"];
    let status = deps
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("unobserved")
        .to_string();
    let mut sig: Vec<(String, String, String)> = deps
        .get("items")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|i| {
                    (
                        i.get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("None")
                            .to_string(),
                        i.get("kind")
                            .and_then(|v| v.as_str())
                            .unwrap_or("None")
                            .to_string(),
                        i.get("mode")
                            .and_then(|v| v.as_str())
                            .unwrap_or("None")
                            .to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    sig.sort();
    (status, sig)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum CompareMode {
    /// Standard 6-dimension regression comparison (requires matching replicas and arrival rate)
    #[default]
    Regression,
    /// Multi-replica horizontal scaling linearity audit (1 -> 2 -> N replicas on same revision and per-replica quota)
    Scaling,
}

pub fn compare_diagnoses(
    baseline_path: &Path,
    candidate_path: &Path,
    baseline_meta_path: Option<&Path>,
    candidate_meta_path: Option<&Path>,
    criteria_path: Option<&Path>,
    allow_unverified_scale: bool,
) -> Result<Value> {
    compare_diagnoses_with_mode(
        baseline_path,
        candidate_path,
        baseline_meta_path,
        candidate_meta_path,
        criteria_path,
        allow_unverified_scale,
        CompareMode::Regression,
        Lang::En,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn compare_diagnoses_with_lang(
    baseline_path: &Path,
    candidate_path: &Path,
    baseline_meta_path: Option<&Path>,
    candidate_meta_path: Option<&Path>,
    criteria_path: Option<&Path>,
    allow_unverified_scale: bool,
    lang: Lang,
) -> Result<Value> {
    compare_diagnoses_with_mode(
        baseline_path,
        candidate_path,
        baseline_meta_path,
        candidate_meta_path,
        criteria_path,
        allow_unverified_scale,
        CompareMode::Regression,
        lang,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn compare_diagnoses_with_mode(
    baseline_path: &Path,
    candidate_path: &Path,
    baseline_meta_path: Option<&Path>,
    candidate_meta_path: Option<&Path>,
    criteria_path: Option<&Path>,
    allow_unverified_scale: bool,
    mode: CompareMode,
    lang: Lang,
) -> Result<Value> {
    let is_scaling = mode == CompareMode::Scaling;
    let base = load_diagnosis(baseline_path)?;
    let cand = load_diagnosis(candidate_path)?;
    let base_meta = match baseline_meta_path {
        Some(p) => Some(load_run_meta(p)?),
        None => None,
    };
    let cand_meta = match candidate_meta_path {
        Some(p) => Some(load_run_meta(p)?),
        None => None,
    };
    let criteria = load_regression_criteria(criteria_path)?;

    let mut blocking: Vec<Value> = Vec::new();
    let mut caveats: Vec<Value> = Vec::new();
    let mut dimensions: Vec<Value> = Vec::new();

    let push_dim = |dims: &mut Vec<Value>,
                    name: &str,
                    b_val: Value,
                    c_val: Value,
                    findings: Vec<Value>,
                    has_block: bool| {
        let status = if has_block {
            "blocking"
        } else if !findings.is_empty() {
            "caveat"
        } else {
            "ok"
        };
        dims.push(json!({
            "dimension": name,
            "status": status,
            "baseline": b_val,
            "candidate": c_val,
            "findings": findings,
        }));
    };

    // 1. Scenario & Load
    let mut f1 = Vec::new();
    let mut b_cnt = blocking.len();
    if base["target"]["service"] != cand["target"]["service"] {
        record_finding(
            &mut blocking,
            &mut f1,
            "scenario_and_load",
            "SERVICE_MISMATCH",
            i18n::reg_finding_msg("SERVICE_MISMATCH", "", lang),
            base["target"]["service"].clone(),
            cand["target"]["service"].clone(),
        );
    }
    if base["target"]["environment"] != cand["target"]["environment"] {
        record_finding(
            &mut blocking,
            &mut f1,
            "scenario_and_load",
            "ENVIRONMENT_MISMATCH",
            i18n::reg_finding_msg("ENVIRONMENT_MISMATCH", "", lang),
            base["target"]["environment"].clone(),
            cand["target"]["environment"].clone(),
        );
    }
    if base["scenario"] != cand["scenario"] {
        record_finding(
            &mut blocking,
            &mut f1,
            "scenario_and_load",
            "SCENARIO_MISMATCH",
            i18n::reg_finding_msg("SCENARIO_MISMATCH", "", lang),
            base["scenario"].clone(),
            cand["scenario"].clone(),
        );
    }
    let plan_keys: &[&str] = if is_scaling {
        &[
            "level",
            "requests_per_iteration",
            "selection",
            "step_weights",
            "chain_services",
        ]
    } else {
        &[
            "level",
            "iterations_per_second",
            "requests_per_iteration",
            "duration_seconds",
            "max_concurrency",
            "selection",
            "step_weights",
            "chain_services",
        ]
    };
    let mut b_plan = Map::new();
    let mut c_plan = Map::new();
    for k in plan_keys {
        b_plan.insert(
            (*k).into(),
            base["facts"]["planned"]
                .get(*k)
                .cloned()
                .unwrap_or(Value::Null),
        );
        c_plan.insert(
            (*k).into(),
            cand["facts"]["planned"]
                .get(*k)
                .cloned()
                .unwrap_or(Value::Null),
        );
    }
    if b_plan != c_plan {
        record_finding(
            &mut blocking,
            &mut f1,
            "scenario_and_load",
            "LOAD_MODEL_MISMATCH",
            i18n::reg_finding_msg("LOAD_MODEL_MISMATCH", "", lang),
            Value::Object(b_plan),
            Value::Object(c_plan),
        );
    }
    let b_verdict = base["verdict"].as_str().unwrap_or("");
    let c_verdict = cand["verdict"].as_str().unwrap_or("");
    if matches!(b_verdict, "invalid_measurement" | "inconclusive")
        || matches!(c_verdict, "invalid_measurement" | "inconclusive")
    {
        record_finding(
            &mut blocking,
            &mut f1,
            "scenario_and_load",
            "MEASUREMENT_NOT_COMPARABLE",
            i18n::reg_finding_msg("MEASUREMENT_NOT_COMPARABLE", "", lang),
            json!(b_verdict),
            json!(c_verdict),
        );
    }
    let b_rps = base["facts"]["arrival"]["steady_rps"].as_f64();
    let c_rps = cand["facts"]["arrival"]["steady_rps"].as_f64();
    let max_arr_drift = criteria["max_arrival_drift_ratio"].as_f64().unwrap();
    if !is_scaling {
        if let (Some(br), Some(cr)) = (b_rps, c_rps) {
            if br > 0.0 && (cr - br).abs() / br > max_arr_drift {
                record_finding(
                    &mut blocking,
                    &mut f1,
                    "scenario_and_load",
                    "ARRIVAL_RATE_DRIFT",
                    i18n::reg_finding_msg("ARRIVAL_RATE_DRIFT", "", lang),
                    json!(br),
                    json!(cr),
                );
            }
        }
    }
    let b_lat_crit = base["criteria"]
        .get("max_p95_latency_ms")
        .cloned()
        .unwrap_or(Value::Null);
    let c_lat_crit = cand["criteria"]
        .get("max_p95_latency_ms")
        .cloned()
        .unwrap_or(Value::Null);
    if b_lat_crit.is_null() != c_lat_crit.is_null() {
        record_finding(
            &mut caveats,
            &mut f1,
            "scenario_and_load",
            "CRITERIA_LATENCY_ASYMMETRIC",
            i18n::reg_finding_msg("CRITERIA_LATENCY_ASYMMETRIC", "", lang),
            b_lat_crit,
            c_lat_crit,
        );
    }
    push_dim(
        &mut dimensions,
        "scenario_and_load",
        json!({"scenario": base["scenario"], "verdict": b_verdict, "steady_rps": b_rps}),
        json!({"scenario": cand["scenario"], "verdict": c_verdict, "steady_rps": c_rps}),
        f1,
        blocking.len() > b_cnt,
    );

    // 2. Revision
    let mut f2 = Vec::new();
    let b_cnt_rev = blocking.len();
    let b_rev = base["target"]["revision"].as_str().unwrap_or("");
    let c_rev = cand["target"]["revision"].as_str().unwrap_or("");
    let comparison_kind = if is_scaling {
        "scaling_audit"
    } else if b_rev == c_rev {
        "same_revision_repeat"
    } else {
        "cross_revision"
    };
    if is_scaling {
        if b_rev != c_rev {
            record_finding(
                &mut blocking,
                &mut f2,
                "revision",
                "REVISION_MISMATCH_FOR_SCALING",
                i18n::reg_finding_msg("REVISION_MISMATCH_FOR_SCALING", "", lang),
                json!(b_rev),
                json!(c_rev),
            );
        }
    } else if b_rev == c_rev {
        record_finding(
            &mut caveats,
            &mut f2,
            "revision",
            "SAME_REVISION",
            i18n::reg_finding_msg("SAME_REVISION", "", lang),
            json!(b_rev),
            json!(c_rev),
        );
    }
    push_dim(
        &mut dimensions,
        "revision",
        json!(b_rev),
        json!(c_rev),
        f2,
        blocking.len() > b_cnt_rev,
    );

    // 3. Quota & Replicas
    let mut f3 = Vec::new();
    b_cnt = blocking.len();
    let b_rep = base["facts"]["service"]
        .get("replica_count")
        .cloned()
        .unwrap_or(Value::Null);
    let c_rep = cand["facts"]["service"]
        .get("replica_count")
        .cloned()
        .unwrap_or(Value::Null);
    let b_rep_n = b_rep.as_i64().filter(|&n| n > 0);
    let c_rep_n = c_rep.as_i64().filter(|&n| n > 0);
    if is_scaling {
        match (b_rep_n, c_rep_n) {
            (Some(br), Some(cr)) if cr > br => {}
            _ => {
                record_finding(
                    &mut blocking,
                    &mut f3,
                    "quota_and_replicas",
                    "SCALING_REPLICAS_NOT_INCREASED",
                    i18n::reg_finding_msg("SCALING_REPLICAS_NOT_INCREASED", "", lang),
                    b_rep.clone(),
                    c_rep.clone(),
                );
            }
        }
    } else if b_rep != c_rep {
        record_finding(
            &mut blocking,
            &mut f3,
            "quota_and_replicas",
            "REPLICA_COUNT_MISMATCH",
            i18n::reg_finding_msg("REPLICA_COUNT_MISMATCH", "", lang),
            b_rep.clone(),
            c_rep.clone(),
        );
    }
    let b_cpu_lim = service_metric_value(&base, "cpu", "total_limit");
    let c_cpu_lim = service_metric_value(&cand, "cpu", "total_limit");
    let b_mem_lim = service_metric_value(&base, "memory", "total_limit");
    let c_mem_lim = service_metric_value(&cand, "memory", "total_limit");
    let per_rep = |tot: Option<f64>, rep: Option<i64>| -> Option<f64> {
        match (tot, rep) {
            (Some(t), Some(r)) if r > 0 => Some(t / r as f64),
            _ => tot,
        }
    };
    let cmp_cpu_b = if is_scaling {
        per_rep(b_cpu_lim, b_rep_n)
    } else {
        b_cpu_lim
    };
    let cmp_cpu_c = if is_scaling {
        per_rep(c_cpu_lim, c_rep_n)
    } else {
        c_cpu_lim
    };
    let cmp_mem_b = if is_scaling {
        per_rep(b_mem_lim, b_rep_n)
    } else {
        b_mem_lim
    };
    let cmp_mem_c = if is_scaling {
        per_rep(c_mem_lim, c_rep_n)
    } else {
        c_mem_lim
    };
    for (metric_name, b_lim, c_lim) in [
        ("cpu", cmp_cpu_b, cmp_cpu_c),
        ("memory", cmp_mem_b, cmp_mem_c),
    ] {
        if b_lim.is_none() != c_lim.is_none() {
            record_finding(
                &mut blocking,
                &mut f3,
                "quota_and_replicas",
                "QUOTA_ASYMMETRIC",
                i18n::reg_finding_msg("QUOTA_ASYMMETRIC", metric_name, lang),
                json!(b_lim),
                json!(c_lim),
            );
        } else if let (Some(bl), Some(cl)) = (b_lim, c_lim) {
            if (bl - cl).abs() > 1e-4 {
                let code = if is_scaling {
                    "PER_REPLICA_QUOTA_MISMATCH"
                } else {
                    "QUOTA_MISMATCH"
                };
                record_finding(
                    &mut blocking,
                    &mut f3,
                    "quota_and_replicas",
                    code,
                    i18n::reg_finding_msg(code, metric_name, lang),
                    json!(round_f64(Some(bl), 4)),
                    json!(round_f64(Some(cl), 4)),
                );
            }
        }
    }
    if b_cpu_lim.is_none() && c_cpu_lim.is_none() && b_mem_lim.is_none() && c_mem_lim.is_none() {
        record_finding(
            &mut caveats,
            &mut f3,
            "quota_and_replicas",
            "QUOTA_UNKNOWN",
            i18n::reg_finding_msg("QUOTA_UNKNOWN", "", lang),
            Value::Null,
            Value::Null,
        );
    }
    push_dim(
        &mut dimensions,
        "quota_and_replicas",
        json!({"replicas": b_rep, "cpu_limit": b_cpu_lim, "memory_limit": b_mem_lim}),
        json!({"replicas": c_rep, "cpu_limit": c_cpu_lim, "memory_limit": c_mem_lim}),
        f3,
        blocking.len() > b_cnt,
    );

    // 4. Data Scale
    let mut f4 = Vec::new();
    b_cnt = blocking.len();
    let b_scale = base_meta
        .as_ref()
        .and_then(|m| m.get("data_scale"))
        .filter(|v| !v.is_null());
    let c_scale = cand_meta
        .as_ref()
        .and_then(|m| m.get("data_scale"))
        .filter(|v| !v.is_null());
    match (b_scale, c_scale) {
        (None, None) => {
            if allow_unverified_scale {
                record_finding(
                    &mut caveats,
                    &mut f4,
                    "data_scale",
                    "DATA_SCALE_UNVERIFIED",
                    i18n::reg_finding_msg("DATA_SCALE_UNVERIFIED_CAVEAT", "", lang),
                    Value::Null,
                    Value::Null,
                );
            } else {
                record_finding(
                    &mut blocking,
                    &mut f4,
                    "data_scale",
                    "DATA_SCALE_UNVERIFIED",
                    i18n::reg_finding_msg("DATA_SCALE_UNVERIFIED_BLOCK", "", lang),
                    Value::Null,
                    Value::Null,
                );
            }
        }
        (Some(bs), None) => {
            record_finding(
                &mut blocking,
                &mut f4,
                "data_scale",
                "DATA_SCALE_ASYMMETRIC",
                i18n::reg_finding_msg("DATA_SCALE_ASYMMETRIC", "", lang),
                bs.clone(),
                Value::Null,
            );
        }
        (None, Some(cs)) => {
            record_finding(
                &mut blocking,
                &mut f4,
                "data_scale",
                "DATA_SCALE_ASYMMETRIC",
                i18n::reg_finding_msg("DATA_SCALE_ASYMMETRIC", "", lang),
                Value::Null,
                cs.clone(),
            );
        }
        (Some(bs), Some(cs)) => {
            if bs["dataset"] != cs["dataset"] {
                record_finding(
                    &mut blocking,
                    &mut f4,
                    "data_scale",
                    "DATA_SCALE_MISMATCH",
                    i18n::reg_finding_msg("DATA_SCALE_DATASET_MISMATCH", "", lang),
                    bs["dataset"].clone(),
                    cs["dataset"].clone(),
                );
            } else {
                let br = bs["records"].as_i64().unwrap() as f64;
                let cr = cs["records"].as_i64().unwrap() as f64;
                let drift = (cr - br).abs() / br;
                if drift > criteria["max_data_scale_drift_ratio"].as_f64().unwrap() {
                    record_finding(
                        &mut blocking,
                        &mut f4,
                        "data_scale",
                        "DATA_SCALE_MISMATCH",
                        i18n::reg_finding_msg("DATA_SCALE_RECORDS_MISMATCH", "", lang),
                        bs["records"].clone(),
                        cs["records"].clone(),
                    );
                }
            }
        }
    }
    push_dim(
        &mut dimensions,
        "data_scale",
        b_scale.cloned().unwrap_or(Value::Null),
        c_scale.cloned().unwrap_or(Value::Null),
        f4,
        blocking.len() > b_cnt,
    );

    // 5. Sampling
    let mut f5 = Vec::new();
    b_cnt = blocking.len();
    let b_src = base["facts"]["service"]
        .get("source")
        .cloned()
        .unwrap_or(Value::Null);
    let c_src = cand["facts"]["service"]
        .get("source")
        .cloned()
        .unwrap_or(Value::Null);
    let b_step = base["windows"]
        .get("service_range")
        .and_then(|r| r.get("step_seconds"))
        .cloned()
        .unwrap_or(Value::Null);
    let c_step = cand["windows"]
        .get("service_range")
        .and_then(|r| r.get("step_seconds"))
        .cloned()
        .unwrap_or(Value::Null);
    let b_trim = base["criteria"]
        .get("steady_trim_seconds")
        .cloned()
        .unwrap_or(Value::Null);
    let c_trim = cand["criteria"]
        .get("steady_trim_seconds")
        .cloned()
        .unwrap_or(Value::Null);
    if b_src != c_src {
        record_finding(
            &mut blocking,
            &mut f5,
            "sampling",
            "SAMPLING_SOURCE_MISMATCH",
            i18n::reg_finding_msg("SAMPLING_SOURCE_MISMATCH", "", lang),
            b_src.clone(),
            c_src.clone(),
        );
    }
    if b_step != c_step {
        record_finding(
            &mut blocking,
            &mut f5,
            "sampling",
            "SAMPLING_STEP_MISMATCH",
            i18n::reg_finding_msg("SAMPLING_STEP_MISMATCH", "", lang),
            b_step.clone(),
            c_step.clone(),
        );
    }
    if b_trim != c_trim {
        record_finding(
            &mut blocking,
            &mut f5,
            "sampling",
            "STEADY_TRIM_MISMATCH",
            i18n::reg_finding_msg("STEADY_TRIM_MISMATCH", "", lang),
            b_trim.clone(),
            c_trim.clone(),
        );
    }
    let bad_gaps_of = |doc: &Value| -> Vec<String> {
        let mut s = BTreeSet::new();
        if let Some(arr) = doc["gaps"].as_array() {
            for g in arr {
                if let Some(gs) = g.as_str() {
                    if SAMPLING_BLOCKING_GAPS.contains(&gs) {
                        s.insert(gs.to_string());
                    }
                }
            }
        }
        s.into_iter().collect()
    };
    let b_bad = bad_gaps_of(&base);
    let c_bad = bad_gaps_of(&cand);
    if !b_bad.is_empty() || !c_bad.is_empty() {
        record_finding(
            &mut blocking,
            &mut f5,
            "sampling",
            "SAMPLING_INCOMPLETE",
            i18n::reg_finding_msg("SAMPLING_INCOMPLETE", "", lang),
            json!(b_bad),
            json!(c_bad),
        );
    }
    let b_rec_obs = base["facts"]["recovery"]
        .get("observed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let c_rec_obs = cand["facts"]["recovery"]
        .get("observed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if b_rec_obs != c_rec_obs {
        record_finding(
            &mut caveats,
            &mut f5,
            "sampling",
            "RECOVERY_ASYMMETRIC",
            i18n::reg_finding_msg("RECOVERY_ASYMMETRIC", "", lang),
            json!(b_rec_obs),
            json!(c_rec_obs),
        );
    }
    push_dim(
        &mut dimensions,
        "sampling",
        json!({"source": b_src, "step_seconds": b_step, "steady_trim_seconds": b_trim}),
        json!({"source": c_src, "step_seconds": c_step, "steady_trim_seconds": c_trim}),
        f5,
        blocking.len() > b_cnt,
    );

    // 6. Dependencies
    let mut f6 = Vec::new();
    b_cnt = blocking.len();
    let (b_dep_status, b_dep_sig) = dep_signature(&base);
    let (c_dep_status, c_dep_sig) = dep_signature(&cand);
    let sig_json = |s: &[(String, String, String)]| -> Value {
        Value::Array(s.iter().map(|(a, b, c)| json!([a, b, c])).collect())
    };
    if b_dep_status != c_dep_status {
        record_finding(
            &mut blocking,
            &mut f6,
            "dependencies",
            "DEPENDENCY_OBSERVATION_ASYMMETRIC",
            i18n::reg_finding_msg("DEPENDENCY_OBSERVATION_ASYMMETRIC", "", lang),
            json!(b_dep_status),
            json!(c_dep_status),
        );
    } else if b_dep_status == "unobserved" {
        record_finding(
            &mut caveats,
            &mut f6,
            "dependencies",
            "DEPENDENCIES_UNOBSERVED",
            i18n::reg_finding_msg("DEPENDENCIES_UNOBSERVED", "", lang),
            json!(b_dep_status),
            json!(c_dep_status),
        );
    } else {
        let b_names: Vec<(&str, &str)> = b_dep_sig
            .iter()
            .map(|(n, k, _)| (n.as_str(), k.as_str()))
            .collect();
        let c_names: Vec<(&str, &str)> = c_dep_sig
            .iter()
            .map(|(n, k, _)| (n.as_str(), k.as_str()))
            .collect();
        if b_names != c_names {
            record_finding(
                &mut blocking,
                &mut f6,
                "dependencies",
                "DEPENDENCY_SET_MISMATCH",
                i18n::reg_finding_msg("DEPENDENCY_SET_MISMATCH", "", lang),
                json!(b_names),
                json!(c_names),
            );
        } else if b_dep_sig != c_dep_sig {
            record_finding(
                &mut blocking,
                &mut f6,
                "dependencies",
                "DEPENDENCY_MODE_MISMATCH",
                i18n::reg_finding_msg("DEPENDENCY_MODE_MISMATCH", "", lang),
                sig_json(&b_dep_sig),
                sig_json(&c_dep_sig),
            );
        } else if b_dep_sig.iter().any(|(_, _, m)| m == "mock") {
            record_finding(
                &mut caveats,
                &mut f6,
                "dependencies",
                "DEPENDENCIES_MOCKED",
                i18n::reg_finding_msg("DEPENDENCIES_MOCKED", "", lang),
                sig_json(&b_dep_sig),
                sig_json(&c_dep_sig),
            );
        }
    }
    push_dim(
        &mut dimensions,
        "dependencies",
        json!({"status": b_dep_status, "items": sig_json(&b_dep_sig)}),
        json!({"status": c_dep_status, "items": sig_json(&c_dep_sig)}),
        f6,
        blocking.len() > b_cnt,
    );

    // Objective deltas
    let mut deltas = Map::new();
    deltas.insert("steady_rps".into(), metric_delta(b_rps, c_rps, "req/s"));
    deltas.insert(
        "business_request_success_rate".into(),
        metric_delta(
            base["facts"]["business"]["request_success_rate"].as_f64(),
            cand["facts"]["business"]["request_success_rate"].as_f64(),
            "ratio",
        ),
    );
    deltas.insert(
        "business_iteration_success_rate".into(),
        metric_delta(
            base["facts"]["business"]["iteration_success_rate"].as_f64(),
            cand["facts"]["business"]["iteration_success_rate"].as_f64(),
            "ratio",
        ),
    );
    deltas.insert(
        "http_error_rate".into(),
        metric_delta(
            base["facts"]["http"]["error_rate"].as_f64(),
            cand["facts"]["http"]["error_rate"].as_f64(),
            "ratio",
        ),
    );
    deltas.insert(
        "p95_latency_ms".into(),
        metric_delta(
            base["facts"]["latency_ms"]["p95"].as_f64(),
            cand["facts"]["latency_ms"]["p95"].as_f64(),
            "ms",
        ),
    );
    deltas.insert(
        "p99_latency_ms".into(),
        metric_delta(
            base["facts"]["latency_ms"]["p99"].as_f64(),
            cand["facts"]["latency_ms"]["p99"].as_f64(),
            "ms",
        ),
    );
    deltas.insert(
        "service_cpu_peak_cores".into(),
        metric_delta(
            service_metric_value(&base, "cpu", "peak"),
            service_metric_value(&cand, "cpu", "peak"),
            "cores",
        ),
    );
    deltas.insert(
        "service_memory_peak_mib".into(),
        metric_delta(
            service_metric_value(&base, "memory", "peak"),
            service_metric_value(&cand, "memory", "peak"),
            "MiB",
        ),
    );

    let comparable = blocking.is_empty();
    let mut regressions = Vec::new();
    let mut improvements = Vec::new();
    let mut retest_plan = Vec::new();

    let verdict = if !comparable {
        let codes: Vec<String> = blocking
            .iter()
            .filter_map(|i| i["code"].as_str().map(String::from))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        retest_plan.push(json!({
            "action": "align_comparable_conditions",
            "reason": i18n::reg_finding_msg("ALIGN_RETEST", "", lang),
            "blocking_codes": codes,
        }));
        "not_comparable"
    } else {
        for entry in deltas.values_mut() {
            entry["status"] = json!("unchanged");
        }
        if b_verdict == "verified_lower_bound" && c_verdict == "threshold_breached" {
            regressions.push(json!({
                "code": "VERDICT_REGRESSED",
                "metric": "verdict",
                "baseline": b_verdict,
                "candidate": c_verdict,
                "message": i18n::reg_finding_msg("VERDICT_REGRESSED", "", lang),
            }));
        } else if b_verdict == "threshold_breached" && c_verdict == "verified_lower_bound" {
            improvements.push(json!({
                "code": "VERDICT_IMPROVED",
                "metric": "verdict",
                "baseline": b_verdict,
                "candidate": c_verdict,
                "message": i18n::reg_finding_msg("VERDICT_IMPROVED", "", lang),
            }));
        }

        let max_biz_drop = criteria["max_business_success_drop"].as_f64().unwrap();
        for key in [
            "business_request_success_rate",
            "business_iteration_success_rate",
        ] {
            let item = deltas.get_mut(key).unwrap();
            if let Some(d) = item["delta"].as_f64() {
                if -d > max_biz_drop {
                    item["status"] = json!("regressed");
                    regressions.push(json!({
                        "code": "BUSINESS_SUCCESS_REGRESSED",
                        "metric": key,
                        "baseline": item["baseline"],
                        "candidate": item["candidate"],
                        "delta": d,
                        "message": i18n::reg_biz_drop_msg(key, d.abs(), lang),
                    }));
                } else if d > 0.0 {
                    item["status"] = json!("improved");
                    improvements.push(json!({
                        "code": "BUSINESS_SUCCESS_IMPROVED",
                        "metric": key,
                        "baseline": item["baseline"],
                        "candidate": item["candidate"],
                        "delta": d,
                        "message": i18n::reg_biz_imp_msg(key, d, lang),
                    }));
                }
            }
        }

        let max_http_inc = criteria["max_http_error_rate_increase"].as_f64().unwrap();
        {
            let item = deltas.get_mut("http_error_rate").unwrap();
            if let Some(d) = item["delta"].as_f64() {
                if d > max_http_inc {
                    item["status"] = json!("regressed");
                    regressions.push(json!({
                        "code": "HTTP_ERROR_RATE_REGRESSED",
                        "metric": "http_error_rate",
                        "baseline": item["baseline"],
                        "candidate": item["candidate"],
                        "delta": d,
                        "message": i18n::reg_http_err_msg(d, lang),
                    }));
                }
            }
        }

        for (key, ratio_key, min_key, reg_code, imp_code) in [
            (
                "p95_latency_ms",
                "max_p95_latency_increase_ratio",
                "min_latency_delta_ms",
                "P95_LATENCY_REGRESSED",
                "P95_LATENCY_IMPROVED",
            ),
            (
                "service_cpu_peak_cores",
                "max_cpu_increase_ratio",
                "min_cpu_delta_cores",
                "CPU_PEAK_REGRESSED",
                "CPU_PEAK_IMPROVED",
            ),
            (
                "service_memory_peak_mib",
                "max_memory_increase_ratio",
                "min_memory_delta_mib",
                "MEMORY_PEAK_REGRESSED",
                "MEMORY_PEAK_IMPROVED",
            ),
        ] {
            let item = deltas.get_mut(key).unwrap();
            let (Some(d), Some(rc)) = (item["delta"].as_f64(), item["ratio_change"].as_f64())
            else {
                continue;
            };
            let max_r = criteria[ratio_key].as_f64().unwrap();
            let min_d = criteria[min_key].as_f64().unwrap();
            let unit = item["unit"].as_str().unwrap_or("").to_string();
            if rc > max_r && d >= min_d {
                item["status"] = json!("regressed");
                regressions.push(json!({
                    "code": reg_code,
                    "metric": key,
                    "baseline": item["baseline"],
                    "candidate": item["candidate"],
                    "delta": d,
                    "ratio_change": rc,
                    "message": i18n::reg_metric_reg_msg(key, rc, d, &unit, lang),
                }));
            } else if -rc >= max_r && -d >= min_d {
                item["status"] = json!("improved");
                improvements.push(json!({
                    "code": imp_code,
                    "metric": key,
                    "baseline": item["baseline"],
                    "candidate": item["candidate"],
                    "delta": d,
                    "ratio_change": rc,
                    "message": i18n::reg_metric_imp_msg(key, rc, lang),
                }));
            }
        }

        if !regressions.is_empty() {
            let codes: Vec<String> = regressions
                .iter()
                .filter_map(|i| i["code"].as_str().map(String::from))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            retest_plan.push(json!({
                "action": "verify_regression_reproducibility",
                "reason": i18n::reg_finding_msg("VERIFY_REG_RETEST", "", lang),
                "regressed_codes": codes,
            }));
            "regressed"
        } else {
            let codes: Vec<String> = caveats
                .iter()
                .filter_map(|i| i["code"].as_str().map(String::from))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            retest_plan.push(json!({
                "action": "record_baseline_or_step_up",
                "reason": i18n::reg_finding_msg("NO_REG_RETEST", "", lang),
                "caveat_codes": codes,
            }));
            "no_regression"
        }
    };

    let mut scaling_audit = Value::Null;
    let final_verdict = if is_scaling && comparable {
        let br = b_rep_n.unwrap_or(1) as f64;
        let cr = c_rep_n.unwrap_or(1) as f64;
        let replica_ratio = cr / br;

        let ok_rps_of = |doc: &Value| -> Option<f64> {
            doc["facts"]["business"]
                .get("steady_ok_rps")
                .and_then(|v| v.as_f64())
                .or_else(|| {
                    let rps = doc["facts"]["arrival"]["steady_rps"].as_f64()?;
                    let ok = doc["facts"]["business"]["request_success_rate"]
                        .as_f64()
                        .unwrap_or(1.0);
                    Some(rps * ok)
                })
        };
        let b_ok_rps = ok_rps_of(&base);
        let c_ok_rps = ok_rps_of(&cand);
        let throughput_gain = match (b_ok_rps, c_ok_rps) {
            (Some(b), Some(c)) if b > 0.0 => Some(c / b),
            _ => None,
        };
        let scaling_efficiency = throughput_gain.map(|g| g / replica_ratio);
        let b_p95 = base["facts"]["latency_ms"]["p95"].as_f64();
        let c_p95 = cand["facts"]["latency_ms"]["p95"].as_f64();
        let p95_amplification = match (b_p95, c_p95) {
            (Some(b), Some(c)) if b > 0.0 => Some(c / b),
            _ => None,
        };
        let b_cpu_pk = service_metric_value(&base, "cpu", "peak");
        let c_cpu_pk = service_metric_value(&cand, "cpu", "peak");
        let cpu_efficiency_ratio = match (b_ok_rps, b_cpu_pk, c_ok_rps, c_cpu_pk) {
            (Some(brps), Some(bc), Some(crps), Some(cc)) if brps > 0.0 && bc > 0.0 && cc > 0.0 => {
                Some((crps / cc) / (brps / bc))
            }
            _ => None,
        };

        let mut contention_signals: Vec<Value> = Vec::new();
        if let Some(eff) = scaling_efficiency {
            if eff < 0.85 {
                contention_signals.push(json!({
                    "code": "SUBLINEAR_THROUGHPUT",
                    "value": round_f64(Some(eff), 4),
                    "message": i18n::scaling_signal_msg("SUBLINEAR_THROUGHPUT", eff, lang),
                }));
            }
        }
        if let (Some(amp), Some(bp), Some(cp)) = (p95_amplification, b_p95, c_p95) {
            if amp >= 1.25 && (cp - bp) >= 10.0 {
                contention_signals.push(json!({
                    "code": "TAIL_LATENCY_AMPLIFICATION",
                    "value": round_f64(Some(amp), 4),
                    "message": i18n::scaling_signal_msg("TAIL_LATENCY_AMPLIFICATION", amp, lang),
                }));
            }
        }
        let b_biz = base["facts"]["business"]["request_success_rate"].as_f64();
        let c_biz = cand["facts"]["business"]["request_success_rate"].as_f64();
        let b_err = base["facts"]["http"]["error_rate"].as_f64();
        let c_err = cand["facts"]["http"]["error_rate"].as_f64();
        let biz_drop = match (b_biz, c_biz) {
            (Some(b), Some(c)) => (b - c).max(0.0),
            _ => 0.0,
        };
        let err_inc = match (b_err, c_err) {
            (Some(b), Some(c)) => (c - b).max(0.0),
            _ => 0.0,
        };
        if biz_drop > 0.005 || err_inc > 0.005 {
            let delta = biz_drop.max(err_inc);
            contention_signals.push(json!({
                "code": "CONFLICT_OR_ERROR_AMPLIFICATION",
                "value": round_f64(Some(delta), 4),
                "message": i18n::scaling_signal_msg("CONFLICT_OR_ERROR_AMPLIFICATION", delta, lang),
            }));
        }
        // Check DB lock-wait amplification across dependencies
        let max_db_lock = |doc: &Value| -> (f64, f64) {
            let mut lock_ms: f64 = 0.0;
            let mut deadlocks: f64 = 0.0;
            if let Some(items) = doc["facts"]["dependencies"]["items"].as_array() {
                for dep in items {
                    if let Some(dbe) = dep.pointer("/metrics/db_engine") {
                        if let Some(lw) = dbe["lock_wait_ms_per_sec_peak"].as_f64() {
                            lock_ms = lock_ms.max(lw);
                        }
                        if let Some(dl) = dbe["deadlocks_per_sec_peak"].as_f64() {
                            deadlocks = deadlocks.max(dl);
                        }
                    }
                }
            }
            (lock_ms, deadlocks)
        };
        let (b_lock, b_dl) = max_db_lock(&base);
        let (c_lock, c_dl) = max_db_lock(&cand);
        if (c_dl > b_dl && c_dl > 0.0)
            || (c_lock >= 100.0 && (b_lock <= 1.0 || c_lock / b_lock >= 2.0))
        {
            let ratio = if b_lock > 1.0 {
                c_lock / b_lock
            } else {
                c_lock
            };
            contention_signals.push(json!({
                "code": "DB_LOCK_AMPLIFICATION",
                "value": round_f64(Some(ratio), 2),
                "message": i18n::scaling_signal_msg("DB_LOCK_AMPLIFICATION", c_lock, lang),
            }));
        }
        if let Some(ce) = cpu_efficiency_ratio {
            if ce < 0.75 {
                contention_signals.push(json!({
                    "code": "CPU_EFFICIENCY_DROP",
                    "value": round_f64(Some(ce), 4),
                    "message": i18n::scaling_signal_msg("CPU_EFFICIENCY_DROP", ce, lang),
                }));
            }
        }

        let classification = match scaling_efficiency {
            Some(e) if e >= 0.85 && contention_signals.is_empty() => "linear",
            Some(e) if e >= 0.60 => "sublinear",
            Some(_) => "poor_or_negative",
            None if contention_signals.is_empty() => "linear",
            None => "sublinear",
        };
        scaling_audit = json!({
            "baseline_replicas": b_rep_n,
            "candidate_replicas": c_rep_n,
            "replica_ratio": round_f64(Some(replica_ratio), 3),
            "baseline_ok_rps": round_f64(b_ok_rps, 3),
            "candidate_ok_rps": round_f64(c_ok_rps, 3),
            "throughput_gain": round_f64(throughput_gain, 4),
            "scaling_efficiency": round_f64(scaling_efficiency, 4),
            "p95_amplification": round_f64(p95_amplification, 4),
            "cpu_efficiency_ratio": round_f64(cpu_efficiency_ratio, 4),
            "classification": classification,
            "contention_signals": contention_signals,
        });

        regressions.clear();
        retest_plan.clear();
        if classification == "linear" {
            retest_plan.push(json!({
                "action": "record_scaling_envelope",
                "reason": i18n::reg_finding_msg("SCALING_LINEAR_RETEST", "", lang),
            }));
            "scaling_linear"
        } else {
            for sig in scaling_audit["contention_signals"].as_array().unwrap() {
                regressions.push(sig.clone());
            }
            retest_plan.push(json!({
                "action": "resolve_multi_replica_contention",
                "reason": i18n::reg_finding_msg("SCALING_SUBLINEAR_RETEST", "", lang),
            }));
            "scaling_sublinear"
        }
    } else {
        verdict
    };
    let verdict = final_verdict;

    let b_lvl = base
        .pointer("/facts/planned/level")
        .and_then(|v| v.as_str())
        .or_else(|| base.get("level").and_then(|v| v.as_str()))
        .map(|s| {
            if matches!(s, "L1" | "L2" | "L3") {
                s
            } else {
                "L1"
            }
        })
        .unwrap_or("L1");
    let c_lvl = cand
        .pointer("/facts/planned/level")
        .and_then(|v| v.as_str())
        .or_else(|| cand.get("level").and_then(|v| v.as_str()))
        .map(|s| {
            if matches!(s, "L1" | "L2" | "L3") {
                s
            } else {
                "L1"
            }
        })
        .unwrap_or("L1");
    let cmp_level = if b_lvl == c_lvl {
        b_lvl.to_string()
    } else {
        format!("{b_lvl}→{c_lvl}")
    };

    let base_params = extract_runtime_params(&base);
    let cand_params = extract_runtime_params(&cand);
    let mut param_keys: BTreeSet<&String> = BTreeSet::new();
    for k in base_params.keys() {
        param_keys.insert(k);
    }
    for k in cand_params.keys() {
        param_keys.insert(k);
    }
    let mut parameter_changes = Vec::new();
    for k in param_keys {
        let bv = base_params.get(k);
        let cv = cand_params.get(k);
        let status = match (bv, cv) {
            (Some(a), Some(b)) if a == b => "unchanged",
            (Some(_), Some(_)) => "changed",
            (None, Some(_)) => "added",
            (Some(_), None) => "removed",
            (None, None) => continue,
        };
        parameter_changes.push(json!({
            "key": k,
            "baseline": bv.cloned().map(Value::String).unwrap_or(Value::Null),
            "candidate": cv.cloned().map(Value::String).unwrap_or(Value::Null),
            "status": status,
        }));
    }

    Ok(json!({
        "schema": 1,
        "level": cmp_level,
        "verdict": verdict,
        "comparison_kind": comparison_kind,
        "allow_unverified_scale": allow_unverified_scale,
        "criteria": criteria,
        "baseline": {
            "run": base.get("run").cloned().unwrap_or(Value::Null),
            "target": base["target"],
            "scenario": base["scenario"],
            "verdict": b_verdict,
            "meta": base_meta.unwrap_or(Value::Null),
        },
        "candidate": {
            "run": cand.get("run").cloned().unwrap_or(Value::Null),
            "target": cand["target"],
            "scenario": cand["scenario"],
            "verdict": c_verdict,
            "meta": cand_meta.unwrap_or(Value::Null),
        },
        "comparability": {
            "comparable": comparable,
            "dimensions": dimensions,
            "blocking": blocking,
            "caveats": caveats,
        },
        "parameter_changes": parameter_changes,
        "scaling_audit": scaling_audit,
        "deltas": Value::Object(deltas),
        "regressions": regressions,
        "improvements": improvements,
        "retest_plan": retest_plan,
    }))
}

fn extract_runtime_params(diag: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(obj) = diag
        .pointer("/facts/runtime_params")
        .and_then(|v| v.as_object())
    {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                out.insert(k.clone(), s.to_string());
            }
        }
    }
    out
}

pub fn fmt_signed_delta(val: f64) -> String {
    let sign = if val >= 0.0 { "+" } else { "" };
    format!("{sign}{val}")
}

pub fn comparison_markdown(result: &Value) -> String {
    comparison_markdown_lang(result, Lang::En)
}

pub fn comparison_markdown_lang(result: &Value, lang: Lang) -> String {
    let base_t = &result["baseline"]["target"];
    let cand_t = &result["candidate"]["target"];
    let comp = &result["comparability"];
    let comparable = comp["comparable"].as_bool().unwrap_or(false);

    let cmp_level = result
        .get("level")
        .and_then(|v| v.as_str())
        .map(|s| if s == "L1.5" { "L1" } else { s })
        .unwrap_or("L1");

    let mut lines = vec![
        i18n::cmp_md_title(cmp_level, lang),
        String::new(),
        format!("- verdict: `{}`", result["verdict"].as_str().unwrap_or("")),
        format!(
            "- comparison_kind: `{}`",
            result["comparison_kind"].as_str().unwrap_or("")
        ),
        format!(
            "- baseline: `{} / {} / {}` (run `{}`, `{}`)",
            base_t["service"].as_str().unwrap_or(""),
            base_t["environment"].as_str().unwrap_or(""),
            base_t["revision"].as_str().unwrap_or(""),
            result["baseline"]["run"].as_str().unwrap_or("unknown"),
            result["baseline"]["verdict"].as_str().unwrap_or(""),
        ),
        format!(
            "- candidate: `{} / {} / {}` (run `{}`, `{}`)",
            cand_t["service"].as_str().unwrap_or(""),
            cand_t["environment"].as_str().unwrap_or(""),
            cand_t["revision"].as_str().unwrap_or(""),
            result["candidate"]["run"].as_str().unwrap_or("unknown"),
            result["candidate"]["verdict"].as_str().unwrap_or(""),
        ),
        format!(
            "- comparable: `{}`",
            if comparable { "True" } else { "False" }
        ),
        String::new(),
        i18n::cmp_md_str("h_dims", lang).to_string(),
        String::new(),
    ];

    if let Some(dims) = comp["dimensions"].as_array() {
        for dim in dims {
            lines.push(format!(
                "- `{}`: `{}`",
                dim["dimension"].as_str().unwrap_or(""),
                dim["status"].as_str().unwrap_or(""),
            ));
        }
    }
    if let Some(blks) = comp["blocking"].as_array() {
        if !blks.is_empty() {
            lines.push(String::new());
            lines.push(i18n::cmp_md_str("h_blocking", lang).into());
            lines.push(String::new());
            for item in blks {
                lines.push(format!(
                    "- `{}` ({}): {}",
                    item["code"].as_str().unwrap_or(""),
                    item["dimension"].as_str().unwrap_or(""),
                    item["message"].as_str().unwrap_or(""),
                ));
            }
        }
    }
    if let Some(cavs) = comp["caveats"].as_array() {
        if !cavs.is_empty() {
            lines.push(String::new());
            lines.push(i18n::cmp_md_str("h_caveats", lang).into());
            lines.push(String::new());
            for item in cavs {
                lines.push(format!(
                    "- `{}` ({}): {}",
                    item["code"].as_str().unwrap_or(""),
                    item["dimension"].as_str().unwrap_or(""),
                    item["message"].as_str().unwrap_or(""),
                ));
            }
        }
    }

    if let Some(pchanges) = result.get("parameter_changes").and_then(|v| v.as_array()) {
        if !pchanges.is_empty() {
            lines.push(String::new());
            lines.push(i18n::cmp_md_str("h_params", lang).into());
            lines.push(String::new());
            lines.push(i18n::cmp_md_str("param_hdr", lang).into());
            lines.push("| --- | --- | --- | --- |".into());
            for item in pchanges {
                lines.push(format!(
                    "| `{}` | {} | {} | `{}` |",
                    item["key"].as_str().unwrap_or(""),
                    item["baseline"].as_str().unwrap_or("—"),
                    item["candidate"].as_str().unwrap_or("—"),
                    item["status"].as_str().unwrap_or(""),
                ));
            }
        }
    }

    lines.push(String::new());
    lines.push(i18n::cmp_md_str("h_deltas", lang).into());
    lines.push(String::new());
    if !comparable {
        lines.push(i18n::cmp_md_str("not_comp_quote", lang).into());
        lines.push(String::new());
    }
    lines.push(i18n::cmp_md_str("table_hdr", lang).into());
    lines.push("| --- | ---: | ---: | ---: | ---: | --- |".into());
    for key in DELTA_KEYS {
        let Some(item) = result["deltas"].get(key) else {
            continue;
        };
        let ratio_str = match item["ratio_change"].as_f64() {
            Some(r) => format!("{:+.1}%", r * 100.0),
            None => "—".into(),
        };
        let delta_str = match item["delta"].as_f64() {
            Some(d) => format!(
                "{} {}",
                fmt_signed_delta(d),
                item["unit"].as_str().unwrap_or("")
            ),
            None => "—".into(),
        };
        let b_str = if item["baseline"].is_null() {
            "—".into()
        } else {
            item["baseline"].to_string()
        };
        let c_str = if item["candidate"].is_null() {
            "—".into()
        } else {
            item["candidate"].to_string()
        };
        lines.push(format!(
            "| {key} | {b_str} | {c_str} | {delta_str} | {ratio_str} | {} |",
            item["status"].as_str().unwrap_or(""),
        ));
    }

    if let Some(sa) = result.get("scaling_audit").filter(|v| v.is_object()) {
        lines.push(String::new());
        lines.push(i18n::cmp_md_str("h_scaling", lang).into());
        lines.push(String::new());
        let br = sa["baseline_replicas"].as_i64().unwrap_or(0);
        let cr = sa["candidate_replicas"].as_i64().unwrap_or(0);
        let tg = sa["throughput_gain"]
            .as_f64()
            .map(|v| format!("{v:.2}x"))
            .unwrap_or_else(|| "—".into());
        let eff = sa["scaling_efficiency"]
            .as_f64()
            .map(|v| format!("{:.1}%", v * 100.0))
            .unwrap_or_else(|| "—".into());
        let p95a = sa["p95_amplification"]
            .as_f64()
            .map(|v| format!("{v:.2}x"))
            .unwrap_or_else(|| "—".into());
        lines.push(format!(
            "- Replicas: `{br} -> {cr}` ({:.2}x) | Throughput Gain: `{tg}` | Scaling Efficiency: `{eff}` | P95 Amplification: `{p95a}` | Classification: `{}`",
            sa["replica_ratio"].as_f64().unwrap_or(0.0),
            sa["classification"].as_str().unwrap_or("unknown"),
        ));
        if let Some(sigs) = sa["contention_signals"].as_array() {
            for sig in sigs {
                lines.push(format!(
                    "- `{}`: {}",
                    sig["code"].as_str().unwrap_or(""),
                    sig["message"].as_str().unwrap_or("")
                ));
            }
        }
    }

    lines.push(String::new());
    lines.push(i18n::cmp_md_str("h_regs", lang).into());
    lines.push(String::new());
    let regs = result["regressions"].as_array();
    if regs.is_some_and(|a| !a.is_empty()) {
        for item in regs.unwrap() {
            lines.push(format!(
                "- {} `{}`: {}",
                i18n::cmp_md_str("reg_prefix", lang),
                item["code"].as_str().unwrap_or(""),
                item["message"].as_str().unwrap_or(""),
            ));
        }
    } else if comparable {
        lines.push(i18n::cmp_md_str("no_reg", lang).into());
    } else {
        lines.push(i18n::cmp_md_str("not_eval", lang).into());
    }
    if let Some(imps) = result["improvements"].as_array() {
        for item in imps {
            lines.push(format!(
                "- {} `{}`: {}",
                i18n::cmp_md_str("imp_prefix", lang),
                item["code"].as_str().unwrap_or(""),
                item["message"].as_str().unwrap_or(""),
            ));
        }
    }

    lines.push(String::new());
    lines.push(i18n::cmp_md_str("h_retest", lang).into());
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
