//! Stateless sharding (`--shard i/N`), sparse log-linear HDR latency histograms,
//! and offline multi-shard artifact merging (`lc merge`).

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const MAX_SHARDS: u32 = 256;
const SUB_BITS: u32 = 7;
const SUB_BUCKETS: u64 = 1_u64 << SUB_BITS; // 128 sub-buckets per octave (< 0.4% max relative error)
const LINEAR_CUTOFF_US: u64 = SUB_BUCKETS * 2; // 256 us exact 1-us resolution
const MAX_TRACKED_US: u64 = 3_600_000_000; // 1 hour in microseconds
const MAX_MERGED_L3_TRACES: usize = 5000;

#[derive(Debug, Clone)]
pub struct MergeError(pub String);

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MergeError {}

pub type Result<T> = std::result::Result<T, MergeError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(MergeError(msg.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardSpec {
    pub index: u32,
    pub total: u32,
}

impl fmt::Display for ShardSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.index, self.total)
    }
}

pub fn parse_shard_spec(raw: &str) -> std::result::Result<ShardSpec, String> {
    let trimmed = raw.trim();
    let Some((i_str, n_str)) = trimmed.split_once('/') else {
        return Err("shard must use INDEX/TOTAL format (e.g. 1/4)".into());
    };
    let index: u32 = i_str
        .trim()
        .parse()
        .map_err(|_| "shard index must be a positive integer".to_string())?;
    let total: u32 = n_str
        .trim()
        .parse()
        .map_err(|_| "shard total must be a positive integer".to_string())?;
    if total == 0 || total > MAX_SHARDS {
        return Err(format!("shard total must be between 1 and {MAX_SHARDS}"));
    }
    if index == 0 || index > total {
        return Err(format!("shard index must be between 1 and {total}"));
    }
    Ok(ShardSpec { index, total })
}

pub fn validate_run_group(raw: &str) -> std::result::Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("run group must be 1..64 characters".into());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("run group may only contain [A-Za-z0-9._-]".into());
    }
    Ok(trimmed.to_string())
}

/// Exact conservation split: `sum_{i=1..=N} partition_share(V, i/N) == V`.
pub fn partition_share(total_val: u64, shard: ShardSpec) -> u64 {
    let n = shard.total as u64;
    let base = total_val / n;
    let rem = total_val % n;
    base + if (shard.index as u64) <= rem { 1 } else { 0 }
}

/// Disjoint strided global iteration ID across shards:
/// as `shard.index` spans `1..=N` and `local_iter` spans `0..partition_share(M, shard)`,
/// this produces the exact bijection `{0, 1, ..., M - 1}`.
pub fn global_iter_index(local_iter: u64, shard: Option<ShardSpec>) -> u64 {
    match shard {
        None => local_iter,
        Some(s) => (s.index as u64 - 1).saturating_add(local_iter.saturating_mul(s.total as u64)),
    }
}

/// Sparse log-linear HDR histogram in pure Rust (zero external crates).
/// Achieves < 0.4% worst-case relative error across 1 us .. 1 hour with exact min/max/count.
#[derive(Debug, Clone, Default)]
pub struct LogLinearHistogram {
    count: u64,
    min_ms: Option<f64>,
    max_ms: Option<f64>,
    sum_ms: f64,
    buckets: BTreeMap<u32, u64>,
}

impl LogLinearHistogram {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_samples(samples: &[f64]) -> Self {
        let mut h = Self::new();
        for &s in samples {
            h.record_ms(s);
        }
        h
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn record_ms(&mut self, value_ms: f64) {
        if !value_ms.is_finite() || value_ms < 0.0 {
            return;
        }
        let clamped_ms = value_ms.min((MAX_TRACKED_US as f64) / 1000.0);
        let us = (clamped_ms * 1000.0).round() as u64;
        let bucket = us_to_bucket(us.min(MAX_TRACKED_US));
        self.count = self.count.saturating_add(1);
        self.min_ms = Some(self.min_ms.map_or(value_ms, |m| m.min(value_ms)));
        self.max_ms = Some(self.max_ms.map_or(value_ms, |m| m.max(value_ms)));
        self.sum_ms += value_ms;
        *self.buckets.entry(bucket).or_insert(0) += 1;
    }

    pub fn merge(&mut self, other: &Self) {
        if other.count == 0 {
            return;
        }
        self.count = self.count.saturating_add(other.count);
        if let Some(om) = other.min_ms {
            self.min_ms = Some(self.min_ms.map_or(om, |m| m.min(om)));
        }
        if let Some(ox) = other.max_ms {
            self.max_ms = Some(self.max_ms.map_or(ox, |m| m.max(ox)));
        }
        self.sum_ms += other.sum_ms;
        for (&b, &c) in &other.buckets {
            *self.buckets.entry(b).or_insert(0) += c;
        }
    }

    pub fn percentile_ms(&self, p: f64) -> Option<f64> {
        if self.count == 0 {
            return None;
        }
        let min_v = self.min_ms.unwrap_or(0.0);
        let max_v = self.max_ms.unwrap_or(min_v);
        if self.count == 1 || (max_v - min_v).abs() < f64::EPSILON {
            return Some(round3(min_v));
        }
        let p_clamped = p.clamp(0.0, 1.0);
        let target = ((self.count as f64 * p_clamped).ceil() as u64).clamp(1, self.count);
        let mut cum: u64 = 0;
        for (&bucket, &c) in &self.buckets {
            let prev = cum;
            cum = cum.saturating_add(c);
            if cum >= target {
                let (low_us, width_us) = bucket_bounds_us(bucket);
                let frac = if c <= 1 {
                    0.5
                } else {
                    ((target - prev) as f64 - 0.5).max(0.0) / (c as f64)
                };
                let est_ms = (low_us as f64 + (width_us as f64) * frac) / 1000.0;
                return Some(round3(est_ms.clamp(min_v, max_v)));
            }
        }
        Some(round3(max_v))
    }

    pub fn latency_summary(&self) -> Value {
        if self.count == 0 {
            return json!({
                "observed": 0,
                "p50": Value::Null,
                "p95": Value::Null,
                "p99": Value::Null,
                "max": Value::Null,
            });
        }
        json!({
            "observed": self.count,
            "p50": self.percentile_ms(0.50),
            "p95": self.percentile_ms(0.95),
            "p99": self.percentile_ms(0.99),
            "max": self.max_ms.map(round3),
        })
    }

    pub fn to_json(&self) -> Value {
        let pairs: Vec<Value> = self.buckets.iter().map(|(&b, &c)| json!([b, c])).collect();
        json!({
            "count": self.count,
            "min_ms": self.min_ms.map(round3),
            "max_ms": self.max_ms.map(round3),
            "sum_ms": round3(self.sum_ms),
            "buckets": pairs,
        })
    }

    pub fn from_json(val: &Value) -> Option<Self> {
        let obj = val.as_object()?;
        let count = obj.get("count")?.as_u64()?;
        let min_ms = obj.get("min_ms").and_then(|v| v.as_f64());
        let max_ms = obj.get("max_ms").and_then(|v| v.as_f64());
        let sum_ms = obj.get("sum_ms").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let mut buckets = BTreeMap::new();
        if let Some(arr) = obj.get("buckets").and_then(|v| v.as_array()) {
            for item in arr {
                let pair = item.as_array()?;
                if pair.len() != 2 {
                    return None;
                }
                let b = pair[0].as_u64()? as u32;
                let c = pair[1].as_u64()?;
                if c > 0 {
                    *buckets.entry(b).or_insert(0) += c;
                }
            }
        }
        let sum_counts: u64 = buckets.values().sum();
        if count > 0 && sum_counts == 0 {
            return None;
        }
        Some(Self {
            count: if count > 0 { count } else { sum_counts },
            min_ms,
            max_ms,
            sum_ms,
            buckets,
        })
    }
}

fn us_to_bucket(us: u64) -> u32 {
    if us < LINEAR_CUTOFF_US {
        return us as u32;
    }
    let msb = 63 - us.leading_zeros();
    let shift = msb - SUB_BITS;
    let sub = ((us >> shift) & (SUB_BUCKETS - 1)) as u32;
    let octave = msb - SUB_BITS;
    (SUB_BUCKETS as u32) + octave * (SUB_BUCKETS as u32) + sub
}

fn bucket_bounds_us(bucket: u32) -> (u64, u64) {
    let cutoff = LINEAR_CUTOFF_US as u32;
    if bucket < cutoff {
        return (bucket as u64, 1);
    }
    let sb = SUB_BUCKETS as u32;
    let octave = (bucket / sb) - 1;
    let sub = (bucket % sb) as u64;
    let shift = octave;
    let low = (SUB_BUCKETS + sub) << shift;
    let width = 1_u64 << shift;
    (low, width)
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

fn rate_opt(num: u64, den: u64) -> Value {
    if den > 0 {
        json!(round4(num as f64 / den as f64))
    } else {
        Value::Null
    }
}

#[derive(Debug, Clone)]
pub struct MergeOutcome {
    pub execution: Value,
    pub metrics: Value,
    pub exit_code: u8,
}

struct LoadedShard {
    index: u32,
    total: u32,
    run_group: Option<String>,
    execution: Value,
    metrics: Option<Value>,
}

fn resolve_execution_path(input: &Path) -> Result<PathBuf> {
    if input.is_dir() {
        let candidate = input.join("execution.json");
        if candidate.is_file() {
            return Ok(candidate);
        }
        return fail(format!(
            "shard directory '{}' does not contain execution.json",
            input.display()
        ));
    }
    if input.is_file() {
        return Ok(input.to_path_buf());
    }
    fail(format!("shard input '{}' does not exist", input.display()))
}

fn read_json_file(path: &Path, label: &str) -> Result<Value> {
    let text = fs::read_to_string(path)
        .map_err(|_| MergeError(format!("unable to read {label}: {}", path.display())))?;
    serde_json::from_str(&text)
        .map_err(|_| MergeError(format!("invalid JSON in {label}: {}", path.display())))
}

fn load_shard(input: &Path) -> Result<LoadedShard> {
    let exec_path = resolve_execution_path(input)?;
    let execution = read_json_file(&exec_path, "execution.json")?;
    if execution.get("schema").and_then(|v| v.as_i64()) != Some(1) {
        return fail("every shard execution.json must use schema 1");
    }
    let Some(shard_obj) = execution.get("shard").and_then(|v| v.as_object()) else {
        return fail("input execution.json is missing shard metadata (run with --shard i/N)");
    };
    let index = shard_obj
        .get("index")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| MergeError("shard.index is invalid".into()))?;
    let total = shard_obj
        .get("total")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| MergeError("shard.total is invalid".into()))?;
    if !(2..=MAX_SHARDS).contains(&total) || index == 0 || index > total {
        return fail(format!(
            "invalid shard coordinates {index}/{total}; total must be 2..={MAX_SHARDS}"
        ));
    }
    let run_group = shard_obj
        .get("run_group")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let metrics = if let Some(mf) = execution.get("metrics_file").and_then(|v| v.as_str()) {
        if mf.is_empty()
            || mf == "."
            || mf == ".."
            || Path::new(mf).file_name().and_then(|s| s.to_str()) != Some(mf)
        {
            return fail("shard execution.json has invalid metrics_file");
        }
        let mp = exec_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(mf);
        if mp.is_file() {
            Some(read_json_file(&mp, "metrics.json")?)
        } else {
            return fail(format!(
                "missing sibling metrics file '{}' for shard {index}/{total}",
                mp.display()
            ));
        }
    } else {
        None
    };

    Ok(LoadedShard {
        index,
        total,
        run_group,
        execution,
        metrics,
    })
}

fn merge_hist_from_pointer(shards: &[LoadedShard], pointer: &str) -> Option<LogLinearHistogram> {
    let mut merged = LogLinearHistogram::new();
    let mut found_any = false;
    for s in shards {
        let Some(ref m) = s.metrics else {
            continue;
        };
        if let Some(hval) = m.pointer(pointer) {
            if let Some(h) = LogLinearHistogram::from_json(hval) {
                merged.merge(&h);
                found_any = true;
            }
        }
    }
    if found_any {
        Some(merged)
    } else {
        None
    }
}

fn merge_latency_fallback(summaries: &[&Value]) -> Value {
    let mut observed: u64 = 0;
    let mut max_v: Option<f64> = None;
    let mut p50_max: Option<f64> = None;
    let mut p95_max: Option<f64> = None;
    let mut p99_max: Option<f64> = None;
    for s in summaries {
        let obs = s.get("observed").and_then(|v| v.as_u64()).unwrap_or(0);
        observed = observed.saturating_add(obs);
        if obs == 0 {
            continue;
        }
        if let Some(v) = s.get("max").and_then(|v| v.as_f64()) {
            max_v = Some(max_v.map_or(v, |cur| cur.max(v)));
        }
        if let Some(v) = s.get("p50").and_then(|v| v.as_f64()) {
            p50_max = Some(p50_max.map_or(v, |cur| cur.max(v)));
        }
        if let Some(v) = s.get("p95").and_then(|v| v.as_f64()) {
            p95_max = Some(p95_max.map_or(v, |cur| cur.max(v)));
        }
        if let Some(v) = s.get("p99").and_then(|v| v.as_f64()) {
            p99_max = Some(p99_max.map_or(v, |cur| cur.max(v)));
        }
    }
    if observed == 0 {
        return json!({"observed": 0, "p50": Value::Null, "p95": Value::Null, "p99": Value::Null, "max": Value::Null});
    }
    json!({
        "observed": observed,
        "p50": p50_max.map(round3),
        "p95": p95_max.map(round3),
        "p99": p99_max.map(round3),
        "max": max_v.map(round3),
    })
}

fn format_unix_iso(unix_secs: i64) -> String {
    DateTime::<Utc>::from_timestamp(unix_secs, 0)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default()
}

/// Merge a complete set of `N` sharded `execution.json` + `metrics.json` artifacts offline.
pub fn merge_shards(inputs: &[PathBuf], allow_non_overlapping: bool) -> Result<MergeOutcome> {
    if inputs.len() < 2 {
        return fail("lc merge requires at least 2 shard inputs");
    }
    let mut shards = Vec::with_capacity(inputs.len());
    for inp in inputs {
        shards.push(load_shard(inp)?);
    }
    shards.sort_by_key(|s| s.index);

    let expected_total = shards[0].total;
    if shards.len() != expected_total as usize {
        return fail(format!(
            "incomplete shard set: expected {expected_total} shards, got {}",
            shards.len()
        ));
    }
    let mut seen_idx = HashSet::new();
    for (pos, s) in shards.iter().enumerate() {
        if s.total != expected_total {
            return fail(format!(
                "mismatched shard.total: expected {expected_total}, shard {} reported {}",
                s.index, s.total
            ));
        }
        if !seen_idx.insert(s.index) {
            return fail(format!(
                "duplicate shard index {}/{expected_total}",
                s.index
            ));
        }
        let want = (pos as u32) + 1;
        if s.index != want {
            return fail(format!(
                "missing shard {want}/{expected_total}; all shards 1..={expected_total} are required"
            ));
        }
    }

    let first = &shards[0];
    let first_target = &first.execution["target"];
    let first_scenario = first.execution["scenario"].as_str().unwrap_or("");
    let first_level = first
        .execution
        .get("level")
        .and_then(|v| v.as_str())
        .unwrap_or("L1");
    let first_scope = first.execution["target_scope"].as_str().unwrap_or("");
    let first_group = &first.run_group;

    let mut merged_runtime_params: BTreeMap<String, String> = BTreeMap::new();
    let mut min_start: i64 = i64::MAX;
    let mut max_start: i64 = i64::MIN;
    let mut min_end: i64 = i64::MAX;
    let mut max_end: i64 = i64::MIN;
    let mut max_actual_dur: f64 = 0.0;

    for s in &shards {
        if &s.execution["target"] != first_target {
            return fail(format!(
                "shard {}/{expected_total} target does not match shard 1",
                s.index
            ));
        }
        if s.execution["scenario"].as_str().unwrap_or("") != first_scenario {
            return fail(format!(
                "shard {}/{expected_total} scenario does not match shard 1",
                s.index
            ));
        }
        let lvl = s
            .execution
            .get("level")
            .and_then(|v| v.as_str())
            .unwrap_or("L1");
        if lvl != first_level {
            return fail(format!(
                "shard {}/{expected_total} level ({lvl}) does not match shard 1 ({first_level})",
                s.index
            ));
        }
        if s.execution["target_scope"].as_str().unwrap_or("") != first_scope {
            return fail(format!(
                "shard {}/{expected_total} target_scope does not match shard 1",
                s.index
            ));
        }
        if &s.run_group != first_group {
            return fail(format!(
                "shard {}/{expected_total} run_group does not match shard 1",
                s.index
            ));
        }
        if let Some(rp) = s
            .execution
            .get("runtime_params")
            .and_then(|v| v.as_object())
        {
            for (k, v) in rp {
                if let Some(vs) = v.as_str() {
                    if let Some(prev) = merged_runtime_params.get(k) {
                        if prev != vs {
                            return fail(format!(
                                "conflicting runtime_params[{k}] across shards ('{prev}' vs '{vs}')"
                            ));
                        }
                    } else {
                        merged_runtime_params.insert(k.clone(), vs.to_string());
                    }
                }
            }
        }
        let Some(win) = s.execution.get("window").and_then(|v| v.as_object()) else {
            return fail(format!(
                "shard {}/{expected_total} has no execution window (cannot merge dry-run or pre-flight failed shards)",
                s.index
            ));
        };
        let su = win
            .get("started_unix")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| MergeError("shard window.started_unix is missing".into()))?;
        let eu = win
            .get("ended_unix")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| MergeError("shard window.ended_unix is missing".into()))?;
        let ad = win
            .get("actual_duration_seconds")
            .and_then(|v| v.as_f64())
            .unwrap_or((eu - su).max(0) as f64);
        min_start = min_start.min(su);
        max_start = max_start.max(su);
        min_end = min_end.min(eu);
        max_end = max_end.max(eu);
        max_actual_dur = max_actual_dur.max(ad);
    }

    let window_skew_seconds = (max_start - min_start).max(0);
    let windows_disjoint = max_start > min_end;
    let window_overlap_seconds = if windows_disjoint {
        0
    } else {
        (min_end - max_start).max(0)
    };
    if windows_disjoint && !allow_non_overlapping {
        return fail(format!(
            "shard execution windows do not overlap (skew={window_skew_seconds}s); pass --allow-non-overlapping only for intentional offline replay"
        ));
    }

    let merged_run_id = match first_group {
        Some(g) => format!("{g}-merged"),
        None => format!("merged-{}", Uuid::new_v4().simple()),
    };

    // Reconstruct merged load descriptor by summing per-shard slices.
    let mut sum_ips: u64 = 0;
    let mut sum_iters: u64 = 0;
    let mut sum_req_count: u64 = 0;
    let mut sum_max_total: u64 = 0;
    let mut sum_max_conc: u64 = 0;
    let mut max_dur_s: u64 = 1;
    for s in &shards {
        let ld = &s.execution["load"];
        sum_ips += ld["iterations_per_second"].as_u64().unwrap_or(0);
        sum_iters += ld["iterations"].as_u64().unwrap_or(0);
        sum_req_count += ld["request_count"].as_u64().unwrap_or(0);
        sum_max_total += ld["max_total_requests"].as_u64().unwrap_or(0);
        sum_max_conc += ld["max_concurrency"].as_u64().unwrap_or(0);
        max_dur_s = max_dur_s.max(ld["duration_seconds"].as_u64().unwrap_or(1));
    }
    let mut merged_load = first.execution["load"].clone();
    merged_load["iterations_per_second"] = json!(sum_ips.max(1));
    merged_load["duration_seconds"] = json!(max_dur_s);
    merged_load["iterations"] = json!(sum_iters.max(1));
    merged_load["request_count"] = json!(sum_req_count.max(1));
    merged_load["max_total_requests"] = json!(sum_max_total.max(sum_req_count).max(1));
    merged_load["max_concurrency"] = json!(sum_max_conc.max(1));

    // Merge 1-second metrics buckets and generator headroom (taking MAX cpu/memory across shards!).
    #[derive(Default)]
    struct MergedBucket {
        iterations: u64,
        dropped_iterations: u64,
        requests: u64,
        http_failed: u64,
        business_ok_requests: u64,
        business_failed_requests: u64,
        business_ok_iterations: u64,
        business_failed_iterations: u64,
        peak_vus: Option<u64>,
        hist: LogLinearHistogram,
        fallback_lats: Vec<Value>,
    }

    let mut bucket_map: BTreeMap<i64, MergedBucket> = BTreeMap::new();
    let mut headroom_by_ts: BTreeMap<i64, (Option<f64>, Option<f64>)> = BTreeMap::new();
    let mut headroom_sources: BTreeSet<String> = BTreeSet::new();
    let mut shard_reports: Vec<Value> = Vec::with_capacity(shards.len());
    let mut histogram_fallback = false;

    for s in &shards {
        let mut shard_peak_cpu: Option<f64> = None;
        let mut shard_peak_mem: Option<f64> = None;
        if let Some(ref m) = s.metrics {
            if let Some(arr) = m.get("buckets").and_then(|v| v.as_array()) {
                for b in arr {
                    let Some(ts) = b.get("ts").and_then(|v| v.as_i64()) else {
                        continue;
                    };
                    let mb = bucket_map.entry(ts).or_default();
                    mb.iterations += b["iterations"].as_u64().unwrap_or(0);
                    mb.dropped_iterations += b["dropped_iterations"].as_u64().unwrap_or(0);
                    mb.requests += b["requests"].as_u64().unwrap_or(0);
                    mb.http_failed += b["http_failed"].as_u64().unwrap_or(0);
                    mb.business_ok_requests += b["business_ok_requests"].as_u64().unwrap_or(0);
                    mb.business_failed_requests +=
                        b["business_failed_requests"].as_u64().unwrap_or(0);
                    mb.business_ok_iterations += b["business_ok_iterations"].as_u64().unwrap_or(0);
                    mb.business_failed_iterations +=
                        b["business_failed_iterations"].as_u64().unwrap_or(0);
                    if let Some(pv) = b.get("peak_vus").and_then(|v| v.as_u64()) {
                        mb.peak_vus = Some(mb.peak_vus.unwrap_or(0) + pv);
                    }
                    if let Some(hval) = b.get("hist") {
                        if let Some(h) = LogLinearHistogram::from_json(hval) {
                            mb.hist.merge(&h);
                        }
                    } else if let Some(lval) = b.get("latency_ms") {
                        mb.fallback_lats.push(lval.clone());
                    }
                }
            }
            if let Some(hr) = m.get("generator_headroom").and_then(|v| v.as_object()) {
                if let Some(src) = hr.get("source").and_then(|v| v.as_str()) {
                    if src != "unavailable" && !src.is_empty() {
                        headroom_sources.insert(src.to_string());
                    }
                }
                if let Some(samples) = hr.get("samples").and_then(|v| v.as_array()) {
                    for sm in samples {
                        let Some(ts) = sm.get("ts").and_then(|v| v.as_i64()) else {
                            continue;
                        };
                        let cpu = sm.get("cpu_ratio").and_then(|v| v.as_f64());
                        let mem = sm.get("memory_ratio").and_then(|v| v.as_f64());
                        if let Some(c) = cpu {
                            shard_peak_cpu = Some(shard_peak_cpu.map_or(c, |m| m.max(c)));
                        }
                        if let Some(mm) = mem {
                            shard_peak_mem = Some(shard_peak_mem.map_or(mm, |m| m.max(mm)));
                        }
                        let entry = headroom_by_ts.entry(ts).or_insert((None, None));
                        if let Some(c) = cpu {
                            entry.0 = Some(entry.0.map_or(c, |cur| cur.max(c)));
                        }
                        if let Some(mm) = mem {
                            entry.1 = Some(entry.1.map_or(mm, |cur| cur.max(mm)));
                        }
                    }
                }
            }
        }
        shard_reports.push(json!({
            "index": s.index,
            "total": s.total,
            "run": s.execution["run"],
            "status": s.execution["status"],
            "reason": s.execution["reason"],
            "actual_requests": s.execution["summary"]["actual_requests"],
            "http_failed_requests": s.execution["summary"]["http_failed_requests"],
            "dropped_iterations": s.execution["summary"]["dropped_iterations"],
            "peak_cpu_ratio": shard_peak_cpu.map(round4),
            "peak_memory_ratio": shard_peak_mem.map(round4),
        }));
    }

    let mut merged_peak_vus: Option<u64> = None;
    let mut merged_buckets: Vec<Value> = Vec::with_capacity(bucket_map.len());
    for (ts, mb) in &bucket_map {
        if let Some(pv) = mb.peak_vus {
            merged_peak_vus = Some(merged_peak_vus.map_or(pv, |cur| cur.max(pv)));
        }
        let lat_val = if !mb.hist.is_empty() {
            mb.hist.latency_summary()
        } else {
            if mb.requests > 0 {
                histogram_fallback = true;
            }
            let refs: Vec<&Value> = mb.fallback_lats.iter().collect();
            merge_latency_fallback(&refs)
        };
        let mut bobj = json!({
            "ts": ts,
            "iterations": mb.iterations,
            "dropped_iterations": mb.dropped_iterations,
            "requests": mb.requests,
            "http_failed": mb.http_failed,
            "business_ok_requests": mb.business_ok_requests,
            "business_failed_requests": mb.business_failed_requests,
            "business_ok_iterations": mb.business_ok_iterations,
            "business_failed_iterations": mb.business_failed_iterations,
            "peak_vus": mb.peak_vus,
            "latency_ms": lat_val,
        });
        if !mb.hist.is_empty() {
            bobj["hist"] = mb.hist.to_json();
        }
        merged_buckets.push(bobj);
    }

    // Sum 4-layer summary counters.
    let mut planned_iterations: u64 = 0;
    let mut planned_requests: u64 = 0;
    let mut completed_iterations: u64 = 0;
    let mut dropped_iterations: u64 = 0;
    let mut actual_requests: u64 = 0;
    let mut http_failed_requests: u64 = 0;
    let mut biz_ok_reqs: u64 = 0;
    let mut biz_fail_reqs: u64 = 0;
    let mut biz_ok_iters: u64 = 0;
    let mut biz_fail_iters: u64 = 0;
    let mut sum_shard_peak_vus: u64 = 0;
    let mut any_peak_vus = false;

    for s in &shards {
        let sm = &s.execution["summary"];
        planned_iterations += sm["planned_iterations"]
            .as_u64()
            .unwrap_or_else(|| s.execution["load"]["iterations"].as_u64().unwrap_or(0));
        planned_requests += sm["planned_requests"]
            .as_u64()
            .unwrap_or_else(|| s.execution["load"]["request_count"].as_u64().unwrap_or(0));
        completed_iterations += sm["completed_iterations"].as_u64().unwrap_or(0);
        dropped_iterations += sm["dropped_iterations"].as_u64().unwrap_or(0);
        actual_requests += sm["actual_requests"].as_u64().unwrap_or(0);
        http_failed_requests += sm["http_failed_requests"].as_u64().unwrap_or(0);
        biz_ok_reqs += sm["business_ok_requests"].as_u64().unwrap_or(0);
        biz_fail_reqs += sm["business_failed_requests"].as_u64().unwrap_or(0);
        biz_ok_iters += sm["business_ok_iterations"].as_u64().unwrap_or(0);
        biz_fail_iters += sm["business_failed_iterations"].as_u64().unwrap_or(0);
        if let Some(pv) = sm.get("peak_vus").and_then(|v| v.as_u64()) {
            any_peak_vus = true;
            sum_shard_peak_vus += pv;
        }
    }
    let final_peak_vus = merged_peak_vus.or(if any_peak_vus {
        Some(sum_shard_peak_vus)
    } else {
        None
    });

    // Merge overall + timing breakdown HDR histograms.
    let mut merged_hists = Map::new();
    let overall_lat = match merge_hist_from_pointer(&shards, "/histograms/overall") {
        Some(h) => {
            merged_hists.insert("overall".into(), h.to_json());
            h.latency_summary()
        }
        None => {
            if actual_requests > 0 {
                histogram_fallback = true;
            }
            let refs: Vec<&Value> = shards
                .iter()
                .map(|s| &s.execution["summary"]["latency_ms"])
                .collect();
            merge_latency_fallback(&refs)
        }
    };

    let mut tb_obj = Map::new();
    let mut tb_hists = Map::new();
    for phase in [
        "blocked",
        "connecting",
        "tls_handshaking",
        "sending",
        "waiting",
        "receiving",
    ] {
        let ptr = format!("/histograms/timing_breakdown/{phase}");
        let val = match merge_hist_from_pointer(&shards, &ptr) {
            Some(h) => {
                tb_hists.insert(phase.into(), h.to_json());
                h.latency_summary()
            }
            None => {
                let refs: Vec<&Value> = shards
                    .iter()
                    .filter_map(|s| {
                        s.execution
                            .pointer(&format!("/summary/timing_breakdown_ms/{phase}"))
                    })
                    .collect();
                merge_latency_fallback(&refs)
            }
        };
        tb_obj.insert(phase.into(), val);
    }
    if !tb_hists.is_empty() {
        merged_hists.insert("timing_breakdown".into(), Value::Object(tb_hists));
    }

    let mut summary = json!({
        "planned_iterations": planned_iterations,
        "planned_requests": planned_requests,
        "completed_iterations": completed_iterations,
        "dropped_iterations": dropped_iterations,
        "actual_requests": actual_requests,
        "http_failed_requests": http_failed_requests,
        "business_ok_requests": biz_ok_reqs,
        "business_failed_requests": biz_fail_reqs,
        "business_ok_iterations": biz_ok_iters,
        "business_failed_iterations": biz_fail_iters,
        "peak_vus": final_peak_vus,
        "latency_ms": overall_lat,
        "timing_breakdown_ms": Value::Object(tb_obj),
    });

    // Merge by_step / by_workload / by_phase.
    let (by_step, step_hists) = merge_scoped_array(&shards, "by_step", actual_requests, false);
    if !by_step.is_empty() {
        summary["by_step"] = Value::Array(by_step);
    }
    if !step_hists.is_empty() {
        merged_hists.insert("by_step".into(), Value::Object(step_hists));
    }

    let (by_wl, wl_hists) = merge_scoped_array(&shards, "by_workload", actual_requests, false);
    if !by_wl.is_empty() {
        summary["by_workload"] = Value::Array(by_wl);
    }
    if !wl_hists.is_empty() {
        merged_hists.insert("by_workload".into(), Value::Object(wl_hists));
    }

    let (by_ph, ph_hists) = merge_scoped_array(&shards, "by_phase", actual_requests, true);
    if !by_ph.is_empty() {
        summary["by_phase"] = Value::Array(by_ph);
    }
    if !ph_hists.is_empty() {
        merged_hists.insert("by_phase".into(), Value::Object(ph_hists));
    }

    // Merge slow_traces (top 10 async worst + top HTTP slowest up to 20, deduplicated).
    let merged_slow = merge_slow_traces(&shards);
    if !merged_slow.is_empty() {
        summary["slow_traces"] = Value::Array(merged_slow);
    }

    // Merge sanitized transport/HTTP error_breakdown across shards (sum counts, top 10).
    let mut err_counts: BTreeMap<String, (u64, String)> = BTreeMap::new();
    for s in &shards {
        if let Some(arr) = s.execution["summary"]["error_breakdown"].as_array() {
            for item in arr {
                let Some(code) = item["code"].as_str() else {
                    continue;
                };
                let cnt = item["count"].as_u64().unwrap_or(0);
                if cnt == 0 {
                    continue;
                }
                let sample = item["sample"].as_str().unwrap_or("").to_string();
                let entry = err_counts
                    .entry(code.to_string())
                    .or_insert_with(|| (0, sample.clone()));
                entry.0 = entry.0.saturating_add(cnt);
                if entry.1.is_empty() && !sample.is_empty() {
                    entry.1 = sample;
                }
            }
        }
    }
    if !err_counts.is_empty() {
        let mut items: Vec<(String, (u64, String))> = err_counts.into_iter().collect();
        items.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| a.0.cmp(&b.0)));
        summary["error_breakdown"] = Value::Array(
            items
                .into_iter()
                .take(10)
                .map(|(code, (count, sample))| {
                    json!({
                        "code": code,
                        "count": count,
                        "sample": sample,
                    })
                })
                .collect(),
        );
    }

    // Merge l2_metrics if present.
    let (l2m_opt, l2_sub_h, l2_comp_h) = merge_l2_metrics(&shards);
    if let Some(l2m) = l2m_opt {
        summary["l2_metrics"] = l2m;
    }

    // Merge SSE stream summary counts if any shard emitted sse_metrics.
    let mut sse_total = 0_u64;
    let mut sse_comp = 0_u64;
    let mut sse_events = 0_u64;
    for s in &shards {
        if let Some(sm) = s.execution["summary"]["sse_metrics"].as_object() {
            sse_total = sse_total.saturating_add(
                sm.get("streams_total")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
            );
            sse_comp = sse_comp.saturating_add(
                sm.get("streams_completed")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
            );
            sse_events = sse_events
                .saturating_add(sm.get("events_total").and_then(|v| v.as_u64()).unwrap_or(0));
        }
    }
    if sse_total > 0 {
        summary["sse_metrics"] = json!({
            "streams_total": sse_total,
            "streams_completed": sse_comp,
            "stream_completion_rate": (sse_comp as f64 / sse_total as f64 * 10000.0).round() / 10000.0,
            "events_total": sse_events,
            "avg_events_per_stream": (sse_events as f64 / sse_total as f64 * 100.0).round() / 100.0,
        });
    }

    // Merge WebSocket exchange counts if any shard emitted websocket_metrics.
    let mut ws_total = 0_u64;
    let mut ws_comp = 0_u64;
    let mut ws_sent = 0_u64;
    let mut ws_recv = 0_u64;
    for s in &shards {
        if let Some(wm) = s.execution["summary"]["websocket_metrics"].as_object() {
            ws_total = ws_total.saturating_add(
                wm.get("connections_total")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
            );
            ws_comp = ws_comp.saturating_add(
                wm.get("connections_completed")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
            );
            ws_sent = ws_sent.saturating_add(
                wm.get("messages_sent")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
            );
            ws_recv = ws_recv.saturating_add(
                wm.get("messages_received")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
            );
        }
    }
    if ws_total > 0 {
        summary["websocket_metrics"] = json!({
            "connections_total": ws_total,
            "connections_completed": ws_comp,
            "connection_completion_rate": (ws_comp as f64 / ws_total as f64 * 10000.0).round() / 10000.0,
            "messages_sent": ws_sent,
            "messages_received": ws_recv,
        });
    }
    if let Some(h) = l2_sub_h {
        merged_hists.insert("l2_submit".into(), h.to_json());
    }
    if let Some(h) = l2_comp_h {
        merged_hists.insert("l2_completion".into(), h.to_json());
    }

    // Build merged execution.json descriptor.
    let mut descriptor = first.execution.clone();
    if let Some(obj) = descriptor.as_object_mut() {
        obj.remove("shard");
    }
    descriptor["run"] = json!(merged_run_id);
    descriptor["load"] = merged_load;
    if !merged_runtime_params.is_empty() {
        descriptor["runtime_params"] = json!(merged_runtime_params);
    }

    // Merge l2_lifecycle if present.
    if shards.iter().any(|s| {
        s.execution
            .get("l2_lifecycle")
            .is_some_and(|v| v.is_object())
    }) {
        descriptor["l2_lifecycle"] = merge_l2_lifecycle(&shards);
    }
    // Merge l3_chain if present.
    if shards
        .iter()
        .any(|s| s.execution.get("l3_chain").is_some_and(|v| v.is_object()))
    {
        descriptor["l3_chain"] = merge_l3_chain(&shards);
    }

    // Determine merged status / reason / exit_code.
    let first_stopped = shards
        .iter()
        .find(|s| s.execution["status"].as_str() == Some("stopped"));
    let any_timeout = shards
        .iter()
        .any(|s| s.execution["status"].as_str() == Some("timeout"));
    let any_failed = shards
        .iter()
        .any(|s| s.execution["status"].as_str() == Some("failed"));
    let term_failed = summary
        .pointer("/l2_metrics/terminal_failed")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let (status, reason, exit_code) = if let Some(st) = first_stopped {
        (
            "stopped",
            st.execution["reason"].as_str().unwrap_or("stopped"),
            5_u8,
        )
    } else if any_timeout {
        ("timeout", "timeout", 4_u8)
    } else if any_failed || biz_fail_reqs > 0 || biz_fail_iters > 0 || term_failed > 0 {
        ("failed", "process_exit", 4_u8)
    } else {
        ("passed", "process_exit", 0_u8)
    };

    descriptor["status"] = json!(status);
    descriptor["reason"] = json!(reason);
    descriptor["exit_code"] = json!(if exit_code == 0 { 0 } else { 99 });
    let merged_wall_dur = ((max_end - min_start) as f64).max(max_actual_dur);
    descriptor["window"] = json!({
        "started_at": format_unix_iso(min_start),
        "ended_at": format_unix_iso(max_end),
        "started_unix": min_start,
        "ended_unix": max_end,
        "actual_duration_seconds": round3(merged_wall_dur),
    });
    descriptor["metrics_file"] = json!("metrics.json");
    descriptor["summary"] = summary;
    descriptor["sharding"] = json!({
        "merged": true,
        "total_shards": expected_total,
        "run_group": first_group,
        "window_skew_seconds": window_skew_seconds,
        "window_overlap_seconds": window_overlap_seconds,
        "histogram_fallback": histogram_fallback,
        "shards": shard_reports,
    });

    let hr_source = if headroom_sources.is_empty() {
        "unavailable".to_string()
    } else {
        let joined: Vec<String> = headroom_sources.into_iter().collect();
        format!("sharded-max({})", joined.join("+"))
    };
    let hr_samples: Vec<Value> = headroom_by_ts
        .into_iter()
        .map(|(ts, (cpu, mem))| {
            json!({
                "ts": ts,
                "cpu_ratio": cpu.map(round4),
                "memory_ratio": mem.map(round4),
            })
        })
        .collect();

    let mut metrics_doc = json!({
        "schema": 1,
        "run": merged_run_id,
        "bucket_seconds": 1,
        "started_unix": min_start,
        "ended_unix": max_end,
        "units": {
            "latency_ms": "ms",
            "cpu_ratio": "ratio_0_1",
            "memory_ratio": "ratio_0_1",
        },
        "buckets": merged_buckets,
        "generator_headroom": {
            "source": hr_source,
            "samples": hr_samples,
        },
    });
    if !merged_hists.is_empty() {
        metrics_doc["histograms"] = Value::Object(merged_hists);
    }

    Ok(MergeOutcome {
        execution: descriptor,
        metrics: metrics_doc,
        exit_code,
    })
}

fn merge_scoped_array(
    shards: &[LoadedShard],
    field: &str,
    total_actual_requests: u64,
    is_phase: bool,
) -> (Vec<Value>, Map<String, Value>) {
    #[derive(Default)]
    struct Acc {
        planned_iterations: u64,
        completed_iterations: u64,
        dropped_iterations: u64,
        consumed_count: u64,
        exported_count: u64,
        duration_seconds: Option<f64>,
        requests: u64,
        http_failed: u64,
        biz_ok: u64,
        biz_fail: u64,
        lat_hist: LogLinearHistogram,
        ttfb_hist: LogLinearHistogram,
        fallback_lats: Vec<Value>,
        fallback_ttfbs: Vec<Value>,
        has_iter_fields: bool,
    }

    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, Acc> = HashMap::new();

    for s in shards {
        let Some(arr) = s
            .execution
            .get("summary")
            .and_then(|v| v.get(field))
            .and_then(|v| v.as_array())
        else {
            continue;
        };
        let hist_group = s
            .metrics
            .as_ref()
            .and_then(|m| m.get("histograms"))
            .and_then(|h| h.get(field))
            .and_then(|g| g.as_object());
        for item in arr {
            let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            if !map.contains_key(name) {
                order.push(name.to_string());
            }
            let acc = map.entry(name.to_string()).or_default();
            if item.get("planned_iterations").is_some() {
                acc.has_iter_fields = true;
            }
            acc.planned_iterations += item["planned_iterations"].as_u64().unwrap_or(0);
            acc.completed_iterations += item["completed_iterations"].as_u64().unwrap_or(0);
            acc.dropped_iterations += item["dropped_iterations"].as_u64().unwrap_or(0);
            acc.consumed_count += item["consumed_count"].as_u64().unwrap_or(0);
            acc.exported_count += item["exported_count"].as_u64().unwrap_or(0);
            if let Some(d) = item.get("duration_seconds").and_then(|v| v.as_f64()) {
                acc.duration_seconds = Some(acc.duration_seconds.map_or(d, |cur| cur.max(d)));
            }
            acc.requests += item["requests"].as_u64().unwrap_or(0);
            acc.http_failed += item["http_failed"].as_u64().unwrap_or(0);
            acc.biz_ok += item["business_ok_requests"].as_u64().unwrap_or(0);
            acc.biz_fail += item["business_failed_requests"].as_u64().unwrap_or(0);
            if let Some(hg) = hist_group.and_then(|g| g.get(name)) {
                if let Some(lh) = hg.get("latency_ms").and_then(LogLinearHistogram::from_json) {
                    acc.lat_hist.merge(&lh);
                }
                if let Some(th) = hg.get("ttfb_ms").and_then(LogLinearHistogram::from_json) {
                    acc.ttfb_hist.merge(&th);
                }
            }
            if let Some(lv) = item.get("latency_ms") {
                acc.fallback_lats.push(lv.clone());
            }
            if let Some(tv) = item.get("ttfb_ms") {
                acc.fallback_ttfbs.push(tv.clone());
            }
        }
    }

    let mut rows = Vec::with_capacity(order.len());
    let mut hists = Map::new();
    for name in order {
        let Some(acc) = map.remove(&name) else {
            continue;
        };
        let lat_val = if !acc.lat_hist.is_empty() {
            acc.lat_hist.latency_summary()
        } else {
            let refs: Vec<&Value> = acc.fallback_lats.iter().collect();
            merge_latency_fallback(&refs)
        };
        let ttfb_val = if !acc.ttfb_hist.is_empty() {
            acc.ttfb_hist.latency_summary()
        } else {
            let refs: Vec<&Value> = acc.fallback_ttfbs.iter().collect();
            merge_latency_fallback(&refs)
        };
        if !acc.lat_hist.is_empty() || !acc.ttfb_hist.is_empty() {
            hists.insert(
                name.clone(),
                json!({
                    "latency_ms": acc.lat_hist.to_json(),
                    "ttfb_ms": acc.ttfb_hist.to_json(),
                }),
            );
        }
        let biz_tot = acc.biz_ok + acc.biz_fail;
        let mut obj = Map::new();
        obj.insert("name".into(), json!(name));
        if acc.has_iter_fields {
            obj.insert("planned_iterations".into(), json!(acc.planned_iterations));
            obj.insert(
                "completed_iterations".into(),
                json!(acc.completed_iterations),
            );
            obj.insert("dropped_iterations".into(), json!(acc.dropped_iterations));
        }
        if is_phase {
            obj.insert("consumed_count".into(), json!(acc.consumed_count));
            obj.insert("exported_count".into(), json!(acc.exported_count));
            obj.insert(
                "duration_seconds".into(),
                json!(acc.duration_seconds.map(round3)),
            );
        }
        obj.insert("requests".into(), json!(acc.requests));
        if !is_phase {
            obj.insert(
                "request_share".into(),
                rate_opt(acc.requests, total_actual_requests),
            );
        }
        obj.insert("http_failed".into(), json!(acc.http_failed));
        obj.insert(
            "http_error_rate".into(),
            rate_opt(acc.http_failed, acc.requests),
        );
        obj.insert("business_ok_requests".into(), json!(acc.biz_ok));
        obj.insert("business_failed_requests".into(), json!(acc.biz_fail));
        obj.insert(
            "business_request_success_rate".into(),
            rate_opt(acc.biz_ok, biz_tot),
        );
        obj.insert("latency_ms".into(), lat_val);
        obj.insert("ttfb_ms".into(), ttfb_val);
        rows.push(Value::Object(obj));
    }

    (rows, hists)
}

fn merge_slow_traces(shards: &[LoadedShard]) -> Vec<Value> {
    let mut async_items: Vec<Value> = Vec::new();
    let mut http_items: Vec<Value> = Vec::new();
    for s in shards {
        if let Some(arr) = s
            .execution
            .pointer("/summary/slow_traces")
            .and_then(|v| v.as_array())
        {
            for item in arr {
                if item.get("completion_ms").is_some() {
                    async_items.push(item.clone());
                } else {
                    http_items.push(item.clone());
                }
            }
        }
    }
    async_items.sort_by(|a, b| {
        b["timed_out"]
            .as_bool()
            .unwrap_or(false)
            .cmp(&a["timed_out"].as_bool().unwrap_or(false))
            .then_with(|| {
                (!b["terminal_ok"].as_bool().unwrap_or(true))
                    .cmp(&(!a["terminal_ok"].as_bool().unwrap_or(true)))
            })
            .then_with(|| {
                b["completion_ms"]
                    .as_f64()
                    .unwrap_or(0.0)
                    .total_cmp(&a["completion_ms"].as_f64().unwrap_or(0.0))
            })
    });
    http_items.sort_by(|a, b| {
        b["duration_ms"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&a["duration_ms"].as_f64().unwrap_or(0.0))
    });

    let mut out = Vec::with_capacity(20);
    let mut seen = HashSet::new();
    let async_quota = if async_items.is_empty() { 0 } else { 10 };
    for item in async_items.into_iter().take(async_quota) {
        if let Some(tid) = item.get("trace_id").and_then(|v| v.as_str()) {
            if seen.insert(tid.to_string()) {
                out.push(item);
            }
        }
    }
    for item in http_items {
        if out.len() >= 20 {
            break;
        }
        if let Some(tid) = item.get("trace_id").and_then(|v| v.as_str()) {
            if seen.insert(tid.to_string()) {
                out.push(item);
            }
        }
    }
    out
}

fn merge_l2_metrics(
    shards: &[LoadedShard],
) -> (
    Option<Value>,
    Option<LogLinearHistogram>,
    Option<LogLinearHistogram>,
) {
    let mut present = false;
    let mut sub_ok: u64 = 0;
    let mut sub_fail: u64 = 0;
    let mut term_ok: u64 = 0;
    let mut term_fail: u64 = 0;
    let mut term_to: u64 = 0;
    let mut fallback_sub: Vec<&Value> = Vec::new();
    let mut fallback_comp: Vec<&Value> = Vec::new();
    let mut worst_fairness: Option<Value> = None;

    for s in shards {
        let Some(l2m) = s
            .execution
            .pointer("/summary/l2_metrics")
            .filter(|v| v.is_object())
        else {
            continue;
        };
        present = true;
        sub_ok += l2m["submit_ok"].as_u64().unwrap_or(0);
        sub_fail += l2m["submit_failed"].as_u64().unwrap_or(0);
        term_ok += l2m["terminal_ok"].as_u64().unwrap_or(0);
        term_fail += l2m["terminal_failed"].as_u64().unwrap_or(0);
        term_to += l2m["terminal_timed_out"].as_u64().unwrap_or(0);
        if let Some(v) = l2m.get("submit_latency_ms") {
            fallback_sub.push(v);
        }
        if let Some(v) = l2m.get("completion_latency_ms") {
            fallback_comp.push(v);
        }
        if let Some(af) = l2m.get("async_fairness").filter(|v| v.is_object()) {
            let replace = match &worst_fairness {
                None => true,
                Some(prev) => {
                    let s_new = (
                        af["starvation_suspected"].as_bool().unwrap_or(false),
                        af["timed_out_overtaken_ratio"]
                            .as_f64()
                            .unwrap_or(0.0)
                            .to_bits(),
                    );
                    let s_old = (
                        prev["starvation_suspected"].as_bool().unwrap_or(false),
                        prev["timed_out_overtaken_ratio"]
                            .as_f64()
                            .unwrap_or(0.0)
                            .to_bits(),
                    );
                    s_new > s_old
                }
            };
            if replace {
                worst_fairness = Some(af.clone());
            }
        }
    }
    if !present {
        return (None, None, None);
    }
    let sub_h = merge_hist_from_pointer(shards, "/histograms/l2_submit");
    let comp_h = merge_hist_from_pointer(shards, "/histograms/l2_completion");
    let sub_lat = match &sub_h {
        Some(h) => h.latency_summary(),
        None => merge_latency_fallback(&fallback_sub),
    };
    let comp_lat = match &comp_h {
        Some(h) => h.latency_summary(),
        None => merge_latency_fallback(&fallback_comp),
    };
    let mut out = json!({
        "submit_ok": sub_ok,
        "submit_failed": sub_fail,
        "submit_success_rate": rate_opt(sub_ok, sub_ok + sub_fail),
        "terminal_ok": term_ok,
        "terminal_failed": term_fail,
        "terminal_timed_out": term_to,
        "terminal_success_rate": rate_opt(term_ok, term_ok + term_fail),
        "submit_latency_ms": sub_lat,
        "completion_latency_ms": comp_lat,
    });
    if let Some(af) = worst_fairness {
        out["async_fairness"] = af;
    }
    (Some(out), sub_h, comp_h)
}

fn merge_l2_lifecycle(shards: &[LoadedShard]) -> Value {
    let mut base = shards
        .iter()
        .find_map(|s| s.execution.get("l2_lifecycle").filter(|v| v.is_object()))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let all_misrouting_ok = shards.iter().all(|s| {
        s.execution
            .pointer("/l2_lifecycle/misrouting_probe/passed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    });
    let all_drained = shards.iter().all(|s| {
        s.execution
            .pointer("/l2_lifecycle/drain/drained_cleanly")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    });
    let all_cleanup_ok = shards.iter().all(|s| {
        s.execution
            .pointer("/l2_lifecycle/cleanup/passed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    });
    let all_residue_ok = shards.iter().all(|s| {
        s.execution
            .pointer("/l2_lifecycle/residue_check/passed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    });
    let sum_remaining: i64 = shards
        .iter()
        .filter_map(|s| {
            s.execution
                .pointer("/l2_lifecycle/residue_check/remaining")
                .and_then(|v| v.as_i64())
        })
        .sum();
    if let Some(mp) = base
        .get_mut("misrouting_probe")
        .and_then(|v| v.as_object_mut())
    {
        mp.insert("passed".into(), json!(all_misrouting_ok));
    }
    if let Some(dr) = base.get_mut("drain").and_then(|v| v.as_object_mut()) {
        dr.insert("drained_cleanly".into(), json!(all_drained));
    }
    if let Some(cl) = base.get_mut("cleanup").and_then(|v| v.as_object_mut()) {
        cl.insert("passed".into(), json!(all_cleanup_ok));
    }
    if let Some(rc) = base
        .get_mut("residue_check")
        .and_then(|v| v.as_object_mut())
    {
        rc.insert("passed".into(), json!(all_residue_ok && sum_remaining == 0));
        rc.insert("remaining".into(), json!(sum_remaining));
    }
    base
}

fn merge_l3_chain(shards: &[LoadedShard]) -> Value {
    let mut base = shards
        .iter()
        .find_map(|s| s.execution.get("l3_chain").filter(|v| v.is_object()))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let late_attempted = shards.iter().any(|s| {
        s.execution
            .pointer("/l3_chain/late_callback_probe/attempted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    });
    let late_passed = shards.iter().all(|s| {
        let att = s
            .execution
            .pointer("/l3_chain/late_callback_probe/attempted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        !att || s
            .execution
            .pointer("/l3_chain/late_callback_probe/passed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    });
    let tc_passed = shards.iter().all(|s| {
        s.execution
            .pointer("/l3_chain/trace_collection/passed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    });
    let mut all_traces: Vec<Value> = Vec::new();
    for s in shards {
        if let Some(arr) = s
            .execution
            .pointer("/l3_chain/traces")
            .and_then(|v| v.as_array())
        {
            for t in arr {
                if all_traces.len() >= MAX_MERGED_L3_TRACES {
                    break;
                }
                all_traces.push(t.clone());
            }
        }
    }
    if let Some(lp) = base
        .get_mut("late_callback_probe")
        .and_then(|v| v.as_object_mut())
    {
        lp.insert("attempted".into(), json!(late_attempted));
        lp.insert("passed".into(), json!(late_passed));
    }
    if let Some(tc) = base
        .get_mut("trace_collection")
        .and_then(|v| v.as_object_mut())
    {
        tc.insert("passed".into(), json!(tc_passed && !all_traces.is_empty()));
        tc.insert("trace_count".into(), json!(all_traces.len()));
    }
    base["traces"] = Value::Array(all_traces);
    base
}

#[cfg(test)]
mod tests {
    use super::{
        global_iter_index, parse_shard_spec, partition_share, LogLinearHistogram, ShardSpec,
    };
    use std::collections::HashSet;

    #[test]
    fn shard_partitioning_conserves_totals_and_disjoint_iters() {
        let total = 100_u64;
        let n = 3_u32;
        let mut sum = 0;
        let mut seen = HashSet::new();
        for idx in 1..=n {
            let shard = ShardSpec {
                index: idx,
                total: n,
            };
            let share = partition_share(total, shard);
            sum += share;
            for local in 0..share {
                let g = global_iter_index(local, Some(shard));
                assert!(seen.insert(g), "duplicate global iter {g}");
            }
        }
        assert_eq!(sum, total);
        assert_eq!(seen.len(), total as usize);
        for expected in 0..total {
            assert!(seen.contains(&expected), "missing global iter {expected}");
        }
    }

    #[test]
    fn parse_shard_spec_validates_bounds() {
        assert_eq!(
            parse_shard_spec("2/4").unwrap(),
            ShardSpec { index: 2, total: 4 }
        );
        assert!(parse_shard_spec("0/4").is_err());
        assert!(parse_shard_spec("5/4").is_err());
        assert!(parse_shard_spec("1/0").is_err());
        assert!(parse_shard_spec("1/300").is_err());
        assert!(parse_shard_spec("bad").is_err());
    }

    #[test]
    fn hdr_histogram_merge_matches_raw_percentiles_within_one_percent() {
        // Build 3 shards with very different latency distributions (fast, medium, heavy tail).
        let mut raw_all: Vec<f64> = Vec::new();
        let mut h1 = LogLinearHistogram::new();
        let mut h2 = LogLinearHistogram::new();
        let mut h3 = LogLinearHistogram::new();

        for i in 0..1000 {
            let v1 = 2.0 + (i as f64) * 0.01;
            let v2 = 15.0 + (i as f64) * 0.05;
            let v3 = if i < 900 {
                40.0 + (i as f64) * 0.1
            } else {
                200.0 + ((i - 900) as f64) * 5.0
            };
            h1.record_ms(v1);
            h2.record_ms(v2);
            h3.record_ms(v3);
            raw_all.push(v1);
            raw_all.push(v2);
            raw_all.push(v3);
        }

        // Round-trip through JSON to verify serialization fidelity.
        let mut merged = LogLinearHistogram::from_json(&h1.to_json()).unwrap();
        merged.merge(&LogLinearHistogram::from_json(&h2.to_json()).unwrap());
        merged.merge(&LogLinearHistogram::from_json(&h3.to_json()).unwrap());

        raw_all.sort_by(|a, b| a.total_cmp(b));
        let exact_pct = |p: f64| -> f64 {
            let idx = ((raw_all.len() as f64 * p).ceil() as usize)
                .saturating_sub(1)
                .min(raw_all.len() - 1);
            raw_all[idx]
        };

        assert_eq!(merged.count(), raw_all.len() as u64);
        for p in [0.50, 0.95, 0.99] {
            let exact = exact_pct(p);
            let approx = merged.percentile_ms(p).unwrap();
            let rel_err = (approx - exact).abs() / exact;
            assert!(
                rel_err < 0.01,
                "p{}: approx={approx}, exact={exact}, rel_err={rel_err}",
                (p * 100.0) as u32
            );
        }
        let summary = merged.latency_summary();
        assert_eq!(
            summary["max"].as_f64().unwrap(),
            (raw_all.last().unwrap() * 1000.0).round() / 1000.0
        );
    }
}
