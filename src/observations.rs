//! L0 local observations, validation, unit parsing, and synthetic demo data.

use chrono::{DateTime, TimeZone, Utc};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use uuid::Uuid;

pub const MIB: f64 = 1024.0 * 1024.0;
pub const METRICS: [&str; 4] = ["cpu", "memory", "qps", "backlog"];
pub const RESOURCES: [&str; 2] = ["cpu", "memory"];

#[derive(Debug, Clone)]
pub struct InputError(pub String);

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InputError {}

pub type Result<T> = std::result::Result<T, InputError>;

pub fn require(ok: bool, msg: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(InputError(msg.to_string()))
    }
}

pub fn identifier(value: &str) -> Result<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^[a-z0-9](?:[a-z0-9.-]{0,125}[a-z0-9])?$").expect("valid regex")
    });
    require(
        re.is_match(value) && !value.contains(".."),
        "invalid Kubernetes resource name",
    )?;
    Ok(value.to_string())
}

pub fn short_label(value: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$").expect("regex"));
    re.is_match(value)
}

pub fn read_json(path: &Path) -> Result<Value> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| InputError("local regular JSON file required".into()))?;
    require(
        meta.is_file() && !meta.file_type().is_symlink(),
        "local regular JSON file required",
    )?;
    let text = fs::read_to_string(path)
        .map_err(|_| InputError("invalid JSON encoding or syntax".into()))?;
    serde_json::from_str(&text).map_err(|_| InputError("invalid JSON encoding or syntax".into()))
}

pub fn number_from_value(value: &Value) -> Result<f64> {
    let parsed = match value {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| InputError("unable to parse metric number".into()))?,
        Value::String(s) => s
            .parse::<f64>()
            .map_err(|_| InputError("unable to parse metric number".into()))?,
        _ => return Err(InputError("metric must be a non-negative number".into())),
    };
    require(
        parsed.is_finite() && (0.0..=1e30).contains(&parsed),
        "metric value out of range or non-finite",
    )?;
    Ok(parsed)
}

pub fn quantity(raw: &str, memory: bool) -> Result<f64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^(\d+(?:\.\d+)?|\.\d+)([numkMGTPE]|[KMGTPE]i)?$").expect("regex")
    });
    let caps = re
        .captures(raw)
        .ok_or_else(|| InputError("unsupported Kubernetes resource unit".into()))?;
    let base: f64 = caps[1]
        .parse()
        .map_err(|_| InputError("unable to parse metric number".into()))?;
    let scale = match caps.get(2).map(|m| m.as_str()) {
        None => 1.0,
        Some("n") => 1e-9,
        Some("u") => 1e-6,
        Some("m") => 1e-3,
        Some("k") => 1e3,
        Some("M") => 1e6,
        Some("G") => 1e9,
        Some("T") => 1e12,
        Some("P") => 1e15,
        Some("E") => 1e18,
        Some("Ki") => 1024.0_f64.powi(1),
        Some("Mi") => 1024.0_f64.powi(2),
        Some("Gi") => 1024.0_f64.powi(3),
        Some("Ti") => 1024.0_f64.powi(4),
        Some("Pi") => 1024.0_f64.powi(5),
        Some("Ei") => 1024.0_f64.powi(6),
        _ => return Err(InputError("unsupported Kubernetes resource unit".into())),
    };
    let val = base * scale / if memory { MIB } else { 1.0 };
    require(
        val.is_finite() && (0.0..=1e30).contains(&val),
        "metric value out of range or non-finite",
    )?;
    Ok(val)
}

pub fn validate_config(config: &mut Value) -> Result<()> {
    let obj = config
        .as_object_mut()
        .ok_or_else(|| InputError("missing required fields or unknown config keys".into()))?;
    let required = [
        "service",
        "environment",
        "revision",
        "container",
        "namespace",
    ];
    let allowed: HashSet<&str> = [
        "service",
        "environment",
        "revision",
        "container",
        "namespace",
        "pods",
        "cpu_limit_cores",
        "memory_limit_mib",
        "range",
    ]
    .into_iter()
    .collect();
    for k in &required {
        require(
            obj.contains_key(*k),
            "missing required fields or unknown config keys",
        )?;
    }
    for k in obj.keys() {
        require(
            allowed.contains(k.as_str()),
            "missing required fields or unknown config keys",
        )?;
    }

    let pods: Vec<String> = match obj.get("pods").and_then(|v| v.as_array()) {
        Some(arr) if (1..=500).contains(&arr.len()) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| InputError("sanitized short identifier required".into()))?;
                require(short_label(s), "sanitized short identifier required")?;
                out.push(s.to_string());
            }
            out
        }
        _ => {
            return Err(InputError(
                "1 to 500 pod names must be listed explicitly".into(),
            ))
        }
    };
    for k in &required {
        let s = obj
            .get(*k)
            .and_then(|v| v.as_str())
            .ok_or_else(|| InputError("sanitized short identifier required".into()))?;
        require(short_label(s), "sanitized short identifier required")?;
    }
    let uniq: HashSet<&String> = pods.iter().collect();
    require(uniq.len() == pods.len(), "duplicate pod names in config")?;

    for k in ["cpu_limit_cores", "memory_limit_mib"] {
        if let Some(val) = obj.get(k).cloned() {
            let num = number_from_value(&val)?;
            require(
                num >= 1e-9,
                "resource limits must be positive; omit if unknown",
            )?;
            obj.insert(k.to_string(), json!(num));
        }
    }

    if let Some(rval) = obj.get("range") {
        let robj = rval.as_object().ok_or_else(|| {
            InputError("range requires integer seconds start, end, step_seconds".into())
        })?;
        require(
            robj.len() == 3
                && robj.contains_key("start")
                && robj.contains_key("end")
                && robj.contains_key("step_seconds"),
            "range requires integer seconds start, end, step_seconds",
        )?;
        let start = robj["start"].as_i64().ok_or_else(|| {
            InputError("range requires integer seconds start, end, step_seconds".into())
        })?;
        let end = robj["end"].as_i64().ok_or_else(|| {
            InputError("range requires integer seconds start, end, step_seconds".into())
        })?;
        let step = robj["step_seconds"].as_i64().ok_or_else(|| {
            InputError("range requires integer seconds start, end, step_seconds".into())
        })?;
        require(
            (0..end).contains(&start)
                && end <= 4_102_444_800
                && step > 0
                && (end - start) % step == 0,
            "range must align evenly with step_seconds and contain at least two points",
        )?;
        let count = ((end - start) / step + 1) as usize;
        require(
            count.saturating_mul(pods.len()) <= 1_000_000,
            "range has too many points; shorten span or increase step_seconds",
        )?;
    }
    Ok(())
}

pub struct RawData {
    pub source: String,
    pub series: BTreeMap<String, Vec<Vec<Option<f64>>>>,
    pub times: BTreeMap<usize, String>,
    pub windows: BTreeMap<usize, String>,
    pub active: Option<Vec<Vec<usize>>>,
    pub expected: Option<Vec<Option<usize>>>,
    pub deployment: Option<Value>,
    pub diagnostics: Option<Value>,
}

impl RawData {
    pub fn empty(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            series: BTreeMap::new(),
            times: BTreeMap::new(),
            windows: BTreeMap::new(),
            active: None,
            expected: None,
            deployment: None,
            diagnostics: None,
        }
    }
}

pub fn parse_snapshot(cfg: &Value, payload: &Value) -> Result<RawData> {
    let kind = payload.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let api_ver = payload
        .get("apiVersion")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    require(
        kind == "PodMetricsList" && api_ver.starts_with("metrics.k8s.io/"),
        "Kubernetes PodMetricsList required",
    )?;
    let ns = cfg["namespace"].as_str().unwrap_or("");
    let container = cfg["container"].as_str().unwrap_or("");
    let pods: Vec<&str> = cfg["pods"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();

    let mut data = RawData::empty("kubernetes-snapshot");
    let mut cpu_rows = vec![vec![None]; pods.len()];
    let mut mem_rows = vec![vec![None]; pods.len()];

    static WIN_RE: OnceLock<Regex> = OnceLock::new();
    let win_re = WIN_RE
        .get_or_init(|| Regex::new(r"^(?:\d+(?:\.\d+)?(?:h|m|s|ms|us|ns))+$").expect("regex"));

    let items = payload
        .get("items")
        .and_then(|v| v.as_array())
        .ok_or_else(|| InputError("Kubernetes PodMetricsList required".into()))?;
    for item in items {
        let meta = match item.get("metadata").and_then(|v| v.as_object()) {
            Some(m) => m,
            None => continue,
        };
        if meta.get("namespace").and_then(|v| v.as_str()) != Some(ns) {
            continue;
        }
        let pname = match meta.get("name").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => continue,
        };
        let Some(index) = pods.iter().position(|p| *p == pname) else {
            continue;
        };
        require(!data.times.contains_key(&index), "duplicate pod snapshot")?;
        let containers = item
            .get("containers")
            .and_then(|v| v.as_array())
            .ok_or_else(|| InputError("missing container metrics".into()))?;
        let matches: Vec<&Value> = containers
            .iter()
            .filter(|c| c.get("name").and_then(|v| v.as_str()) == Some(container))
            .collect();
        if matches.is_empty() {
            continue;
        }
        require(matches.len() == 1, "duplicate container in pod snapshot")?;
        let ts_raw = item
            .get("timestamp")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                InputError("invalid or missing timezone in snapshot timestamp".into())
            })?;
        let stamp = DateTime::parse_from_rfc3339(ts_raw)
            .map_err(|_| InputError("invalid or missing timezone in snapshot timestamp".into()))?;
        data.times
            .insert(index, stamp.with_timezone(&Utc).to_rfc3339());
        let window = item
            .get("window")
            .and_then(|v| v.as_str())
            .ok_or_else(|| InputError("invalid sampling window format".into()))?;
        require(win_re.is_match(window), "invalid sampling window format")?;
        data.windows.insert(index, window.to_string());
        if let Some(usage) = matches[0].get("usage").and_then(|v| v.as_object()) {
            if let Some(v) = usage.get("cpu").and_then(|v| v.as_str()) {
                cpu_rows[index][0] = Some(quantity(v, false)?);
            }
            if let Some(v) = usage.get("memory").and_then(|v| v.as_str()) {
                mem_rows[index][0] = Some(quantity(v, true)?);
            }
        }
    }
    let has_any =
        cpu_rows.iter().any(|r| r[0].is_some()) || mem_rows.iter().any(|r| r[0].is_some());
    require(has_any, "no usable container metrics found for target pods")?;
    data.series.insert("cpu".into(), cpu_rows);
    data.series.insert("memory".into(), mem_rows);
    Ok(data)
}

pub fn snapshot_from_dir(cfg: &Value, folder: &Path) -> Result<RawData> {
    parse_snapshot(cfg, &read_json(&folder.join("metrics.json"))?)
}

pub fn prom_matrix(payload: &Value) -> Result<&Vec<Value>> {
    let status = payload.get("status").and_then(|v| v.as_str());
    let data = payload.get("data").and_then(|v| v.as_object());
    let rtype = data
        .and_then(|d| d.get("resultType"))
        .and_then(|v| v.as_str());
    let has_warnings = payload
        .get("warnings")
        .and_then(|v| v.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    require(
        status == Some("success") && rtype == Some("matrix") && !has_warnings,
        "successful warning-free Prometheus matrix response required",
    )?;
    data.and_then(|d| d.get("result"))
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            InputError("successful warning-free Prometheus matrix response required".into())
        })
}

pub fn prom_points(start: i64, end: i64, step: i64, values: &[Value]) -> Result<Vec<(usize, f64)>> {
    let mut prev: i64 = -1;
    let mut out = Vec::new();
    for pair in values {
        let arr = pair
            .as_array()
            .ok_or_else(|| InputError("invalid sample point format".into()))?;
        require(arr.len() >= 2, "invalid sample point format")?;
        let ts = number_from_value(&arr[0])?;
        require(
            (ts - ts.round()).abs() < 1e-6,
            "timestamp out of range, misaligned, or duplicate",
        )?;
        let delta = ts.round() as i64 - start;
        require(
            delta >= 0 && delta <= end - start && delta % step == 0 && delta > prev,
            "timestamp out of range, misaligned, or duplicate",
        )?;
        prev = delta;
        let skip = match &arr[1] {
            Value::Null => true,
            Value::String(s) if matches!(s.as_str(), "NaN" | "+Inf" | "-Inf") => true,
            _ => false,
        };
        if !skip {
            out.push(((delta / step) as usize, number_from_value(&arr[1])?));
        }
    }
    Ok(out)
}

pub fn parse_history<F>(
    cfg: &Value,
    mut fetch: F,
    allow_restart: bool,
    service_label: Option<&str>,
) -> Result<RawData>
where
    F: FnMut(&str) -> Result<Option<Value>>,
{
    let r = cfg["range"]
        .as_object()
        .ok_or_else(|| InputError("missing time range in config".into()))?;
    let start = r["start"].as_i64().unwrap_or(0);
    let end = r["end"].as_i64().unwrap_or(0);
    let step = r["step_seconds"].as_i64().unwrap_or(1);
    let size = ((end - start) / step + 1) as usize;
    let ns = cfg["namespace"].as_str().unwrap_or("");
    let container = cfg["container"].as_str().unwrap_or("");
    let svc_name = service_label.unwrap_or_else(|| cfg["service"].as_str().unwrap_or(""));
    let pods: Vec<&str> = cfg["pods"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();

    let mut data = RawData::empty("prometheus-range");
    for m in METRICS {
        let Some(payload) = fetch(m)? else {
            continue;
        };
        let grouped = RESOURCES.contains(&m);
        let mut rows = vec![vec![None; size]; if grouped { pods.len() } else { 1 }];
        let mut seen: HashSet<usize> = HashSet::new();
        for res in prom_matrix(&payload)? {
            let labels = res
                .get("metric")
                .and_then(|v| v.as_object())
                .ok_or_else(|| InputError("metric series missing labels".into()))?;
            let idx = if grouped {
                require(
                    labels.get("namespace").and_then(|v| v.as_str()) == Some(ns)
                        && labels.get("container").and_then(|v| v.as_str()) == Some(container),
                    "resource series labels do not match target",
                )?;
                let pod = labels.get("pod").and_then(|v| v.as_str()).ok_or_else(|| {
                    InputError("resource series labels do not match target".into())
                })?;
                pods.iter().position(|p| *p == pod).ok_or_else(|| {
                    InputError("resource series labels do not match target".into())
                })?
            } else {
                require(
                    labels.get("service").and_then(|v| v.as_str()) == Some(svc_name)
                        && labels.get("namespace").and_then(|v| v.as_str()) == Some(ns),
                    "business metric series labels do not match target",
                )?;
                0
            };
            require(
                !seen.contains(&idx) || (grouped && allow_restart),
                "multiple series found for the same target; pre-aggregate before exporting",
            )?;
            seen.insert(idx);
            let vals = res
                .get("values")
                .and_then(|v| v.as_array())
                .ok_or_else(|| InputError("metric series missing values".into()))?;
            for (slot, v) in prom_points(start, end, step, vals)? {
                require(
                    rows[idx][slot].is_none(),
                    "overlapping resource series found for the same replica; check duplicate scraping",
                )?;
                rows[idx][slot] = Some(v / if m == "memory" { MIB } else { 1.0 });
            }
        }
        data.series.insert(m.to_string(), rows);
    }
    let has_any = data
        .series
        .values()
        .any(|rows| rows.iter().any(|row| row.iter().any(|v| v.is_some())));
    require(has_any, "no usable historical metrics found")?;
    Ok(data)
}

pub fn history_from_dir(cfg: &Value, folder: &Path) -> Result<RawData> {
    parse_history(
        cfg,
        |m| {
            let p = folder.join(format!("{m}.json"));
            if p.exists() {
                Ok(Some(read_json(&p)?))
            } else {
                Ok(None)
            }
        },
        false,
        None,
    )
}

pub fn demo_data() -> (Value, RawData) {
    let cfg = json!({
        "service": "catalog",
        "environment": "lab",
        "revision": "v1",
        "namespace": "example",
        "container": "api",
        "pods": ["catalog-a", "catalog-b"],
        "cpu_limit_cores": 1.0,
        "memory_limit_mib": 512.0,
        "range": {"start": 1735689600_i64, "end": 1735693140_i64, "step_seconds": 60_i64},
    });
    let load: Vec<f64> = (0..60)
        .map(|i| (1.0 - ((i as f64 - 38.0).abs() / 15.0)).max(0.0))
        .collect();
    let cpu: Vec<Vec<Option<f64>>> = (0..2)
        .map(|j| {
            load.iter()
                .enumerate()
                .map(|(i, x)| {
                    let v = 0.13 + 0.03 * (i as f64 / 2.0).sin() + (0.72 - 0.25 * j as f64) * x;
                    Some((v * 1000.0).round() / 1000.0)
                })
                .collect()
        })
        .collect();
    let mut memory: Vec<Vec<Option<f64>>> = (0..2)
        .map(|j| {
            load.iter()
                .enumerate()
                .map(|(i, x)| {
                    let v = 200.0 + i as f64 + 135.0 * x - 26.0 * j as f64 + 4.0 * (i as f64).cos();
                    Some(v.round())
                })
                .collect()
        })
        .collect();
    for slot in &mut memory[1][15..18] {
        *slot = None;
    }
    let qps: Vec<Vec<Option<f64>>> = vec![load
        .iter()
        .map(|x| Some(12.0 + (88.0 * x).round()))
        .collect()];
    let backlog: Vec<Vec<Option<f64>>> = vec![(0..60)
        .map(|i| Some((18_i64 - 2 * (43_i64 - i as i64).abs()).max(0) as f64))
        .collect()];

    let mut data = RawData::empty("synthetic");
    data.series.insert("cpu".into(), cpu);
    data.series.insert("memory".into(), memory);
    data.series.insert("qps".into(), qps);
    data.series.insert("backlog".into(), backlog);
    (cfg, data)
}

fn calc_stats(row: &[Option<f64>], limit: Option<f64>) -> Value {
    let mut samples: Vec<f64> = row.iter().copied().flatten().collect();
    samples.sort_by(|a, b| a.total_cmp(b));
    let n = samples.len();
    let peak = samples.last().copied();
    let peak_index = peak.and_then(|pk| row.iter().position(|v| *v == Some(pk)));
    let p95 = if n >= 20 {
        let idx = ((n as f64 * 0.95).ceil() as usize).saturating_sub(1);
        Some(samples[idx.min(n - 1)])
    } else {
        None
    };
    let ratio = match (peak, limit) {
        (Some(pk), Some(lim)) if lim > 0.0 => Some(100.0 * pk / lim),
        _ => None,
    };
    json!({
        "observed": n,
        "expected": row.len(),
        "peak": peak,
        "peak_index": peak_index,
        "p95": p95,
        "peak_percent_of_limit": ratio,
    })
}

pub fn utc_iso(seconds: i64) -> String {
    Utc.timestamp_opt(seconds, 0)
        .single()
        .map(|dt| dt.to_rfc3339())
        .unwrap_or_default()
}

pub fn analyze_l0(cfg: &Value, data: &RawData) -> Value {
    let ranged = cfg.get("range").and_then(|v| v.as_object()).is_some();
    let pods = cfg["pods"].as_array().cloned().unwrap_or_default();
    let mut lifetimes: Vec<Vec<usize>> = vec![Vec::new(); pods.len()];
    if let Some(active) = &data.active {
        for (t, slot) in active.iter().enumerate() {
            for &member in slot {
                if member < lifetimes.len() {
                    lifetimes[member].push(t);
                }
            }
        }
    }

    let mut replicas: Vec<Map<String, Value>> = (0..pods.len())
        .map(|i| {
            let mut m = Map::new();
            m.insert("id".into(), json!(format!("P{:02}", i + 1)));
            m.insert(
                "timestamp".into(),
                data.times.get(&i).map(|s| json!(s)).unwrap_or(Value::Null),
            );
            m.insert(
                "window".into(),
                data.windows
                    .get(&i)
                    .map(|s| json!(s))
                    .unwrap_or(Value::Null),
            );
            m
        })
        .collect();

    let cpu_lim = cfg.get("cpu_limit_cores").and_then(|v| v.as_f64());
    let mem_lim = cfg.get("memory_limit_mib").and_then(|v| v.as_f64());
    let mut totals = Map::new();
    let mut gaps: Vec<String> = Vec::new();

    for name in METRICS {
        let Some(rows) = data.series.get(name) else {
            gaps.push(name.to_string());
            continue;
        };
        if rows.is_empty() {
            gaps.push(name.to_string());
            continue;
        }
        let values: Vec<Option<f64>> = if RESOURCES.contains(&name) {
            let lim = if name == "cpu" { cpu_lim } else { mem_lim };
            for (idx, (rep, row)) in replicas.iter_mut().zip(rows.iter()).enumerate() {
                let sample: Vec<Option<f64>> = if data.active.is_some() {
                    lifetimes[idx].iter().map(|&t| row[t]).collect()
                } else {
                    row.clone()
                };
                let mut st = calc_stats(&sample, lim);
                if data.active.is_some() {
                    if let Some(pi) = st["peak_index"].as_u64() {
                        if let Some(orig) = lifetimes[idx].get(pi as usize) {
                            st["peak_index"] = json!(*orig);
                        }
                    }
                }
                rep.insert(name.to_string(), st);
            }
            if !ranged {
                if rows.iter().any(|r| r.first().copied().flatten().is_none()) {
                    gaps.push(name.to_string());
                }
                continue;
            }
            if let (Some(active), Some(expected)) = (&data.active, &data.expected) {
                active
                    .iter()
                    .enumerate()
                    .map(|(t, members)| {
                        let exp = expected.get(t).copied().flatten();
                        let complete = !members.is_empty()
                            && exp == Some(members.len())
                            && members.iter().all(|&p| rows[p][t].is_some());
                        if complete {
                            Some(members.iter().filter_map(|&p| rows[p][t]).sum())
                        } else {
                            None
                        }
                    })
                    .collect()
            } else {
                let len = rows[0].len();
                (0..len)
                    .map(|t| {
                        if rows.iter().all(|r| r[t].is_some()) {
                            Some(rows.iter().filter_map(|r| r[t]).sum())
                        } else {
                            None
                        }
                    })
                    .collect()
            }
        } else {
            rows[0].clone()
        };

        if values.iter().any(|v| v.is_none()) {
            gaps.push(name.to_string());
        }
        let mut st = calc_stats(&values, None);
        if st["observed"].as_u64().unwrap_or(0) > 0 {
            if let Some(r) = cfg.get("range").and_then(|v| v.as_object()) {
                let start = r["start"].as_i64().unwrap_or(0);
                let step = r["step_seconds"].as_i64().unwrap_or(1);
                if let Some(pi) = st["peak_index"].as_i64() {
                    st["peak_at"] = json!(utc_iso(start + pi * step));
                }
            }
        }
        st["values"] = json!(values);
        totals.insert(name.to_string(), st);
    }

    let mut out = Map::new();
    out.insert("schema".into(), json!(1));
    out.insert("level".into(), json!("L0"));
    out.insert("run".into(), json!(Uuid::new_v4().simple().to_string()));
    out.insert(
        "target".into(),
        json!({
            "service": cfg["service"],
            "environment": cfg["environment"],
            "revision": cfg["revision"],
        }),
    );
    out.insert("source".into(), json!(data.source));
    out.insert(
        "range".into(),
        cfg.get("range").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "units".into(),
        json!({"cpu": "cores", "memory": "MiB", "qps": "requests/s", "backlog": "jobs"}),
    );
    out.insert(
        "limits_per_replica".into(),
        json!({"cpu": cpu_lim, "memory": mem_lim}),
    );
    out.insert(
        "replicas".into(),
        Value::Array(replicas.into_iter().map(Value::Object).collect()),
    );
    out.insert("service".into(), Value::Object(totals));
    out.insert("gaps".into(), json!(gaps));
    if let Some(dep) = &data.deployment {
        out.insert("deployment".into(), dep.clone());
    }
    if let Some(diag) = &data.diagnostics {
        out.insert("diagnostics".into(), diag.clone());
    }
    if let (Some(active), Some(expected)) = (&data.active, &data.expected) {
        let running: Vec<usize> = active.iter().map(|s| s.len()).collect();
        out.insert(
            "replica_history".into(),
            json!({"expected": expected, "running": running}),
        );
    }
    Value::Object(out)
}
