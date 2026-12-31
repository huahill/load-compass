//! Native Rust async load engine (tokio + hyper + quinn + h3 + rustls) with microsecond HTTP phase timing,
//! real-time stop guards, L1-L3 execution, misrouting/late-callback probes, drain, cleanup & traces.

use crate::merge::{global_iter_index, partition_share, LogLinearHistogram, ShardSpec};
use crate::planning::{extract_json_path, review_plan};
use crate::tls::{parse_server_name, TlsContext};
use bytes::{Buf, Bytes};
use chrono::{DateTime, Utc};
use http::{HeaderName, HeaderValue, Method, Request, Uri};
use http_body_util::{BodyExt, Full};
use hyper::client::conn::{http1, http2};
use hyper_util::rt::{TokioExecutor, TokioIo};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt;
use std::fs;
use std::io::Write;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinSet;
use url::{form_urlencoded, Url};
use uuid::Uuid;

const MAX_RATE: i64 = 1000;
const MAX_DURATION: i64 = 3600;
const MAX_CONCURRENCY: i64 = 1000;
const MAX_TOTAL_REQUESTS: i64 = 1_000_000;
const MAX_REQUESTS_PER_ITERATION: i64 = 100;
const REMOTE_MAX_RATE: i64 = 50;
const REMOTE_MAX_DURATION: i64 = 600;
const REMOTE_MAX_CONCURRENCY: i64 = 50;
const REMOTE_MAX_TOTAL_REQUESTS: i64 = 10_000;
const L2_REMOTE_MAX_RATE: i64 = 20;
const L2_REMOTE_MAX_DURATION: i64 = 300;
const L2_REMOTE_MAX_CONCURRENCY: i64 = 100;
const L2_REMOTE_MAX_TOTAL_REQUESTS: i64 = 2_000;
pub const DISCOVER_REMOTE_MAX_RATE: i64 = 500;
pub const DISCOVER_REMOTE_MAX_CONCURRENCY: i64 = 256;
pub const DISCOVER_REMOTE_MAX_TOTAL_REQUESTS: i64 = 300_000;
pub const DISCOVER_L2_REMOTE_MAX_RATE: i64 = 100;
pub const DISCOVER_L2_REMOTE_MAX_CONCURRENCY: i64 = 200;
pub const DISCOVER_L2_REMOTE_MAX_TOTAL_REQUESTS: i64 = 60_000;
const BLOCKED_PROD_TOKENS: [&str; 4] = ["prod", "production", "prd", "live"];

#[derive(Debug, Clone)]
pub struct ExecutionInputError(pub String);

impl fmt::Display for ExecutionInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExecutionInputError {}

pub type Result<T> = std::result::Result<T, ExecutionInputError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(ExecutionInputError(msg.into()))
}

fn validated_base_url(value: &str, allow_remote_host: Option<&str>) -> Result<(String, String)> {
    if value.is_empty() {
        return fail("base URL is required");
    }
    let parsed = Url::parse(value).map_err(|_| {
        ExecutionInputError("base URL must be a plain origin without credentials or path".into())
    })?;
    if !matches!(parsed.scheme(), "http" | "https" | "ws" | "wss")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !matches!(parsed.path(), "" | "/")
    {
        return fail("base URL must be a plain origin without credentials or path");
    }
    let host_raw = parsed.host_str().ok_or_else(|| {
        ExecutionInputError("base URL must be a plain origin without credentials or path".into())
    })?;
    let host = host_raw
        .trim_matches(|c| c == '[' || c == ']')
        .to_lowercase();
    let origin = match parsed.port() {
        Some(p) => format!("{}://{}:{}", parsed.scheme(), host_raw, p),
        None => format!("{}://{}", parsed.scheme(), host_raw),
    };
    if matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1") {
        return Ok((origin, "loopback".into()));
    }
    let Some(allowed_raw) = allow_remote_host else {
        return fail(
            "base URL must be a plain loopback origin (for explicitly authorized non-production remote hosts, pass --allow-remote-host <host>)",
        );
    };
    static HOST_RE: OnceLock<Regex> = OnceLock::new();
    let host_re =
        HOST_RE.get_or_init(|| Regex::new(r"^[a-z0-9](?:[a-z0-9.-]{0,251}[a-z0-9])?$").unwrap());
    let allowed = allowed_raw.trim().to_lowercase();
    if !host_re.is_match(&allowed) || allowed.contains("..") || allowed != host {
        return fail("remote base URL host does not match --allow-remote-host");
    }
    Ok((origin, "remote_authorized".into()))
}

fn ensure_non_prod_env(environment: &str) -> Result<()> {
    let low = environment.to_lowercase();
    for tok in low.split(|c: char| !c.is_ascii_alphanumeric()) {
        if BLOCKED_PROD_TOKENS.contains(&tok) {
            return fail("remote execution refuses production environment aliases");
        }
    }
    Ok(())
}

pub fn load_execution_plan(
    path: &Path,
    scenario_name: &str,
    base_url: &str,
    allow_remote_host: Option<&str>,
) -> Result<Value> {
    load_execution_plan_with_guard_mode(path, scenario_name, base_url, allow_remote_host, false)
}

pub fn load_execution_plan_with_guard_mode(
    path: &Path,
    scenario_name: &str,
    base_url: &str,
    allow_remote_host: Option<&str>,
    allow_guarded_discovery_ceiling: bool,
) -> Result<Value> {
    load_execution_plan_with_options(
        path,
        scenario_name,
        base_url,
        allow_remote_host,
        allow_guarded_discovery_ceiling,
        None,
    )
}

pub fn load_execution_plan_for_shard(
    path: &Path,
    scenario_name: &str,
    base_url: &str,
    allow_remote_host: Option<&str>,
    shard: Option<ShardSpec>,
) -> Result<Value> {
    load_execution_plan_with_options(
        path,
        scenario_name,
        base_url,
        allow_remote_host,
        false,
        shard,
    )
}

fn load_execution_plan_with_options(
    path: &Path,
    scenario_name: &str,
    base_url: &str,
    allow_remote_host: Option<&str>,
    allow_guarded_discovery_ceiling: bool,
    shard: Option<ShardSpec>,
) -> Result<Value> {
    let text = fs::read_to_string(path)
        .map_err(|_| ExecutionInputError("unable to read local execution plan".into()))?;
    let document: Value = serde_json::from_str(&text)
        .map_err(|_| ExecutionInputError("unable to read local execution plan".into()))?;
    let doc = document
        .as_object()
        .ok_or_else(|| ExecutionInputError("execution plan must be an object".into()))?;
    if doc.get("schema").and_then(|v| v.as_i64()) != Some(1)
        || doc.get("status").and_then(|v| v.as_str()) != Some("ready")
    {
        return fail("only a ready plan can be executed");
    }
    if scenario_name.is_empty() {
        return fail("scenario name is required");
    }
    let scenarios = doc
        .get("scenarios")
        .and_then(|v| v.as_array())
        .ok_or_else(|| ExecutionInputError("execution plan scenarios are invalid".into()))?;
    let mut seen_names = HashSet::new();
    let mut selected: Option<&Value> = None;
    let mut canon_scenarios = Vec::new();
    for sc in scenarios {
        let smap = sc
            .as_object()
            .ok_or_else(|| ExecutionInputError("execution plan scenarios are invalid".into()))?;
        let name = smap
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ExecutionInputError("execution plan scenarios are invalid".into()))?;
        if !seen_names.insert(name.to_string()) {
            return fail("execution plan contains duplicate scenarios");
        }
        if name == scenario_name {
            selected = Some(sc);
        }
        let mut c = json!({"name": name});
        if let Some(st) = smap.get("steps").filter(|v| !v.is_null()) {
            c["steps"] = st.clone();
        }
        if let Some(wl) = smap.get("workloads").filter(|v| !v.is_null()) {
            c["workloads"] = wl.clone();
        }
        if let Some(ph) = smap.get("phases").filter(|v| !v.is_null()) {
            c["phases"] = ph.clone();
        }
        if let Some(sel) = smap.get("selection") {
            c["selection"] = sel.clone();
        }
        if let Some(hdr) = smap.get("headers_from_env") {
            c["headers_from_env"] = hdr.clone();
        }
        canon_scenarios.push(c);
    }
    let selected = selected.ok_or_else(|| {
        ExecutionInputError("scenario name must identify exactly one scenario".into())
    })?;
    if selected.get("status").and_then(|v| v.as_str()) != Some("ready") {
        return fail("selected scenario is not ready");
    }

    let mut load_copy = doc
        .get("load")
        .and_then(|v| v.as_object())
        .cloned()
        .ok_or_else(|| ExecutionInputError("execution plan is missing load".into()))?;
    load_copy.remove("iterations");
    let mut canonical = json!({
        "schema": 1,
        "target": doc.get("target").cloned().unwrap_or(Value::Null),
        "load": Value::Object(load_copy),
        "scenarios": canon_scenarios,
    });
    if let Some(lv) = doc.get("level") {
        canonical["level"] = lv.clone();
    }
    if let Some(iso) = doc.get("isolation") {
        canonical["isolation"] = iso.clone();
    }
    if let Some(ch) = doc.get("chain") {
        canonical["chain"] = ch.clone();
    }

    let reviewed = review_plan(&canonical)
        .map_err(|_| ExecutionInputError("execution plan failed safety validation".into()))?;
    if reviewed["status"].as_str() != Some("ready") {
        return fail("execution plan failed safety validation");
    }
    let rev_sc = reviewed["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"].as_str() == Some(scenario_name))
        .unwrap();
    for k in ["iterations", "request_count", "requests_per_iteration"] {
        if selected.get(k) != rev_sc.get(k) {
            return fail("execution plan calculations do not match its steps");
        }
    }
    if selected
        .get("selection")
        .and_then(|v| v.as_str())
        .unwrap_or("sequence")
        != rev_sc
            .get("selection")
            .and_then(|v| v.as_str())
            .unwrap_or("sequence")
    {
        return fail("execution plan selection mode does not match reviewed scenario");
    }
    if selected.get("headers_from_env") != rev_sc.get("headers_from_env") {
        return fail("execution plan runtime headers do not match reviewed scenario");
    }

    let level = reviewed
        .get("level")
        .and_then(|v| v.as_str())
        .unwrap_or("L1");
    let is_write_lvl = matches!(level, "L2" | "L3");
    let load = &reviewed["load"];
    let ips = load["iterations_per_second"].as_i64().unwrap_or(0);
    let dur = load["duration_seconds"].as_i64().unwrap_or(0);
    let conc = load["max_concurrency"].as_i64().unwrap_or(0);
    let max_tot = load["max_total_requests"].as_i64().unwrap_or(0);
    let rpi = rev_sc["requests_per_iteration"].as_i64().unwrap_or(0);
    let req_cnt = rev_sc["request_count"].as_i64().unwrap_or(0);
    let mut local_exceeded = Vec::new();
    if ips > MAX_RATE {
        local_exceeded.push(format!("iterations_per_second ({ips} > {MAX_RATE})"));
    }
    if dur > MAX_DURATION {
        local_exceeded.push(format!("duration_seconds ({dur} > {MAX_DURATION})"));
    }
    if conc > MAX_CONCURRENCY {
        local_exceeded.push(format!("max_concurrency ({conc} > {MAX_CONCURRENCY})"));
    }
    if max_tot > MAX_TOTAL_REQUESTS {
        local_exceeded.push(format!(
            "max_total_requests ({max_tot} > {MAX_TOTAL_REQUESTS})"
        ));
    }
    if rpi > MAX_REQUESTS_PER_ITERATION {
        local_exceeded.push(format!(
            "requests_per_iteration ({rpi} > {MAX_REQUESTS_PER_ITERATION})"
        ));
    }
    if req_cnt > MAX_TOTAL_REQUESTS {
        local_exceeded.push(format!("request_count ({req_cnt} > {MAX_TOTAL_REQUESTS})"));
    }
    if req_cnt > max_tot {
        local_exceeded.push(format!(
            "request_count ({req_cnt} > max_total_requests {max_tot})"
        ));
    }
    if !local_exceeded.is_empty() {
        return fail(format!(
            "execution plan exceeds a local hard limit: {}",
            local_exceeded.join(", ")
        ));
    }
    let (base, scope) = validated_base_url(base_url, allow_remote_host)?;
    if scope == "remote_authorized" {
        ensure_non_prod_env(reviewed["target"]["environment"].as_str().unwrap_or(""))?;
        let (r_rate, r_dur, r_conc, r_tot) = if allow_guarded_discovery_ceiling {
            if is_write_lvl {
                (
                    DISCOVER_L2_REMOTE_MAX_RATE,
                    L2_REMOTE_MAX_DURATION,
                    DISCOVER_L2_REMOTE_MAX_CONCURRENCY,
                    DISCOVER_L2_REMOTE_MAX_TOTAL_REQUESTS,
                )
            } else {
                (
                    DISCOVER_REMOTE_MAX_RATE,
                    REMOTE_MAX_DURATION,
                    DISCOVER_REMOTE_MAX_CONCURRENCY,
                    DISCOVER_REMOTE_MAX_TOTAL_REQUESTS,
                )
            }
        } else if is_write_lvl {
            (
                L2_REMOTE_MAX_RATE,
                L2_REMOTE_MAX_DURATION,
                L2_REMOTE_MAX_CONCURRENCY,
                L2_REMOTE_MAX_TOTAL_REQUESTS,
            )
        } else {
            (
                REMOTE_MAX_RATE,
                REMOTE_MAX_DURATION,
                REMOTE_MAX_CONCURRENCY,
                REMOTE_MAX_TOTAL_REQUESTS,
            )
        };
        let (eff_ips, eff_conc, eff_max_tot, eff_req_cnt) = match shard {
            Some(s) => (
                partition_share(ips.max(0) as u64, s) as i64,
                partition_share(conc.max(0) as u64, s).max(1) as i64,
                partition_share(max_tot.max(0) as u64, s) as i64,
                partition_share(req_cnt.max(0) as u64, s) as i64,
            ),
            None => (ips, conc, max_tot, req_cnt),
        };
        let mut remote_exceeded = Vec::new();
        if eff_ips > r_rate {
            remote_exceeded.push(format!("iterations_per_second ({eff_ips} > {r_rate})"));
        }
        if dur > r_dur {
            remote_exceeded.push(format!("duration_seconds ({dur} > {r_dur})"));
        }
        if eff_conc > r_conc {
            remote_exceeded.push(format!("max_concurrency ({eff_conc} > {r_conc})"));
        }
        if eff_max_tot > r_tot {
            remote_exceeded.push(format!("max_total_requests ({eff_max_tot} > {r_tot})"));
        }
        if eff_req_cnt > r_tot {
            remote_exceeded.push(format!("request_count ({eff_req_cnt} > {r_tot})"));
        }
        if !remote_exceeded.is_empty() {
            return fail(format!(
                "execution plan exceeds remote authorized hard limit: {}",
                remote_exceeded.join(", ")
            ));
        }
    }

    let mut load_out = json!({
        "iterations_per_second": ips,
        "duration_seconds": dur,
        "iterations": rev_sc["iterations"],
        "max_total_requests": max_tot,
        "max_concurrency": conc,
        "request_count": req_cnt,
        "requests_per_iteration": rpi,
        "retries": load["retries"],
        "redirects": load["redirects"],
    });
    if is_write_lvl {
        load_out["drain_timeout_seconds"] = load["drain_timeout_seconds"].clone();
    }
    let mut out = json!({
        "schema": 1,
        "scenario": scenario_name,
        "target": reviewed["target"],
        "target_scope": scope,
        "base_url": base,
        "load": load_out,
    });
    if let Some(st) = rev_sc.get("steps").filter(|v| !v.is_null()) {
        out["steps"] = st.clone();
    } else {
        out["steps"] = json!([]);
    }
    if let Some(wl) = rev_sc.get("workloads").filter(|v| !v.is_null()) {
        out["workloads"] = wl.clone();
    }
    if let Some(ph) = rev_sc.get("phases").filter(|v| !v.is_null()) {
        out["phases"] = ph.clone();
    }
    if is_write_lvl {
        out["level"] = json!(level);
        out["isolation"] = reviewed["isolation"].clone();
    }
    if level == "L3" {
        out["chain"] = reviewed["chain"].clone();
    }
    if rev_sc.get("selection").and_then(|v| v.as_str()) == Some("weighted") {
        out["selection"] = json!("weighted");
    }
    if let Some(h) = rev_sc.get("headers_from_env") {
        out["headers_from_env"] = h.clone();
    }
    if execution_uses_protocol(&out, "http3") && !base.starts_with("https://") {
        return fail("protocol http3 requires an https:// base URL");
    }
    Ok(out)
}

fn execution_uses_protocol(execution: &Value, proto: &str) -> bool {
    let has_in_steps = |arr: Option<&Vec<Value>>| -> bool {
        arr.into_iter()
            .flatten()
            .any(|st| st.get("protocol").and_then(|v| v.as_str()) == Some(proto))
    };
    if has_in_steps(execution.get("steps").and_then(|v| v.as_array())) {
        return true;
    }
    for wl in execution["workloads"].as_array().into_iter().flatten() {
        if has_in_steps(wl.get("steps").and_then(|v| v.as_array())) {
            return true;
        }
    }
    for ph in execution["phases"].as_array().into_iter().flatten() {
        if has_in_steps(ph.get("steps").and_then(|v| v.as_array())) {
            return true;
        }
    }
    false
}

/// Partition an execution plan deterministically for a single stateless worker shard `i/N`.
pub fn apply_shard_to_execution(
    execution: &Value,
    shard: ShardSpec,
    run_group: Option<&str>,
) -> Result<Value> {
    let mut out = execution.clone();
    let plan_load = execution["load"].clone();
    let dur = plan_load["duration_seconds"].as_u64().unwrap_or(1).max(1);
    let orig_max_tot = plan_load["max_total_requests"].as_u64().unwrap_or(1);
    let orig_rpi = plan_load["requests_per_iteration"]
        .as_u64()
        .unwrap_or(1)
        .max(1);

    let (s_ips, s_iters, s_reqs, s_conc) = if let Some(wls) =
        out.get_mut("workloads").and_then(|v| v.as_array_mut())
    {
        if !wls.is_empty() {
            let mut sum_ips: u64 = 0;
            let mut sum_iters: u64 = 0;
            let mut sum_reqs: u64 = 0;
            let mut sum_conc: u64 = 0;
            for wl in wls.iter_mut() {
                let w_rate = wl["iterations_per_second"].as_u64().unwrap_or(0);
                let w_dur = wl["duration_seconds"].as_u64().unwrap_or(dur).max(1);
                let w_conc = wl["max_concurrency"]
                    .as_u64()
                    .unwrap_or_else(|| plan_load["max_concurrency"].as_u64().unwrap_or(1));
                let w_sel = wl
                    .get("selection")
                    .and_then(|v| v.as_str())
                    .unwrap_or("sequence");
                let w_steps_len = wl["steps"]
                    .as_array()
                    .map(|a| a.len() as u64)
                    .unwrap_or(1)
                    .max(1);
                let w_rpi = if w_sel == "weighted" { 1 } else { w_steps_len };
                let sw_rate = partition_share(w_rate, shard);
                let sw_conc = if sw_rate == 0 {
                    0
                } else {
                    partition_share(w_conc, shard).max(1)
                };
                let sw_iters = sw_rate.saturating_mul(w_dur);
                let sw_reqs = sw_iters.saturating_mul(w_rpi);
                wl["iterations_per_second"] = json!(sw_rate);
                wl["max_concurrency"] = json!(sw_conc);
                sum_ips = sum_ips.saturating_add(sw_rate);
                sum_iters = sum_iters.saturating_add(sw_iters);
                sum_reqs = sum_reqs.saturating_add(sw_reqs);
                sum_conc = sum_conc.saturating_add(sw_conc);
            }
            if sum_iters == 0 {
                return fail(format!(
                    "shard {shard} receives 0 planned iterations across workloads; reduce shard count"
                ));
            }
            (sum_ips.max(1), sum_iters, sum_reqs.max(1), sum_conc.max(1))
        } else {
            (0, 0, 0, 0)
        }
    } else {
        (0, 0, 0, 0)
    };

    let (s_ips, s_iters, s_reqs, s_conc) = if s_iters > 0 {
        (s_ips, s_iters, s_reqs, s_conc)
    } else if let Some(phs) = out.get_mut("phases").and_then(|v| v.as_array_mut()) {
        if !phs.is_empty() {
            let mut sum_iters: u64 = 0;
            let mut sum_reqs: u64 = 0;
            let mut max_p_ips: u64 = 1;
            let mut max_p_conc: u64 = 1;
            let mut last_export_count: Option<u64> = None;
            for ph in phs.iter_mut() {
                let p_rate = ph["iterations_per_second"]
                    .as_u64()
                    .unwrap_or_else(|| plan_load["iterations_per_second"].as_u64().unwrap_or(1));
                let p_dur = ph["duration_seconds"].as_u64().unwrap_or(dur).max(1);
                let p_conc = ph["max_concurrency"]
                    .as_u64()
                    .unwrap_or_else(|| plan_load["max_concurrency"].as_u64().unwrap_or(1));
                let sp_rate = partition_share(p_rate, shard).max(1);
                let sp_conc = partition_share(p_conc, shard).max(1);
                ph["iterations_per_second"] = json!(sp_rate);
                ph["max_concurrency"] = json!(sp_conc);
                let p_sel = ph
                    .get("selection")
                    .and_then(|v| v.as_str())
                    .unwrap_or("sequence");
                let p_steps_len = ph["steps"]
                    .as_array()
                    .map(|a| a.len() as u64)
                    .unwrap_or(1)
                    .max(1);
                let p_rpi = if p_sel == "weighted" { 1 } else { p_steps_len };
                let sp_iters = if let Some(cnt) = ph.get("count").and_then(|v| v.as_u64()) {
                    let sc = partition_share(cnt, shard);
                    ph["count"] = json!(sc);
                    sc
                } else if ph.get("from_pool").and_then(|v| v.as_str()).is_some() {
                    last_export_count.unwrap_or_else(|| sp_rate.saturating_mul(p_dur))
                } else {
                    sp_rate.saturating_mul(p_dur)
                };
                if ph.get("export_pool").is_some_and(|v| v.is_object()) {
                    last_export_count = Some(sp_iters);
                }
                sum_iters = sum_iters.saturating_add(sp_iters);
                sum_reqs = sum_reqs.saturating_add(sp_iters.saturating_mul(p_rpi));
                max_p_ips = max_p_ips.max(sp_rate);
                max_p_conc = max_p_conc.max(sp_conc);
            }
            if sum_iters == 0 {
                return fail(format!(
                    "shard {shard} receives 0 planned iterations across phases; reduce shard count"
                ));
            }
            (max_p_ips, sum_iters, sum_reqs.max(1), max_p_conc)
        } else {
            let orig_rate = plan_load["iterations_per_second"].as_u64().unwrap_or(1);
            let orig_iters = plan_load["iterations"]
                .as_u64()
                .unwrap_or_else(|| orig_rate.saturating_mul(dur));
            let orig_conc = plan_load["max_concurrency"].as_u64().unwrap_or(1);
            let sr = partition_share(orig_rate, shard);
            if sr == 0 {
                return fail(format!(
                    "iterations_per_second ({orig_rate}) must be >= shard total ({})",
                    shard.total
                ));
            }
            let sc = partition_share(orig_conc, shard).max(1);
            let si = partition_share(orig_iters, shard);
            (sr, si, si.saturating_mul(orig_rpi), sc)
        }
    } else {
        let orig_rate = plan_load["iterations_per_second"].as_u64().unwrap_or(1);
        let orig_iters = plan_load["iterations"]
            .as_u64()
            .unwrap_or_else(|| orig_rate.saturating_mul(dur));
        let orig_conc = plan_load["max_concurrency"].as_u64().unwrap_or(1);
        let sr = partition_share(orig_rate, shard);
        if sr == 0 {
            return fail(format!(
                "iterations_per_second ({orig_rate}) must be >= shard total ({})",
                shard.total
            ));
        }
        let sc = partition_share(orig_conc, shard).max(1);
        let si = partition_share(orig_iters, shard);
        (sr, si, si.saturating_mul(orig_rpi), sc)
    };

    out["load"]["iterations_per_second"] = json!(s_ips);
    out["load"]["iterations"] = json!(s_iters);
    out["load"]["request_count"] = json!(s_reqs);
    out["load"]["max_total_requests"] = json!(s_reqs.max(partition_share(orig_max_tot, shard)));
    out["load"]["max_concurrency"] = json!(s_conc);
    out["shard"] = json!({
        "index": shard.index,
        "total": shard.total,
        "run_group": run_group,
        "plan_load": plan_load,
    });
    Ok(out)
}

pub fn required_env_headers(execution: &Value) -> Vec<String> {
    let mut names = BTreeSet::new();
    let collect_hdrs = |v: &Value, set: &mut BTreeSet<String>| {
        if let Some(h) = v.get("headers_from_env").and_then(|x| x.as_object()) {
            for val in h.values().filter_map(|x| x.as_str()) {
                set.insert(val.to_string());
            }
        }
    };
    collect_hdrs(execution, &mut names);
    for st in execution["steps"].as_array().into_iter().flatten() {
        collect_hdrs(st, &mut names);
    }
    for wl in execution["workloads"].as_array().into_iter().flatten() {
        collect_hdrs(wl, &mut names);
        for st in wl["steps"].as_array().into_iter().flatten() {
            collect_hdrs(st, &mut names);
        }
    }
    for ph in execution["phases"].as_array().into_iter().flatten() {
        collect_hdrs(ph, &mut names);
        for st in ph["steps"].as_array().into_iter().flatten() {
            collect_hdrs(st, &mut names);
        }
    }
    names.into_iter().collect()
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a
}

pub fn smooth_weighted_schedule(weights: &[u64], max_cycle: usize) -> Option<Vec<usize>> {
    if weights.is_empty() {
        return None;
    }
    let div = weights.iter().copied().fold(0_u64, gcd_u64).max(1);
    let reduced: Vec<i64> = weights.iter().map(|w| (*w / div) as i64).collect();
    let total: i64 = reduced.iter().sum();
    if total <= 0 || total as usize > max_cycle {
        return None;
    }
    let mut current = vec![0_i64; reduced.len()];
    let mut schedule = Vec::with_capacity(total as usize);
    for _ in 0..total {
        for (c, w) in current.iter_mut().zip(&reduced) {
            *c += *w;
        }
        let mut best = 0;
        for i in 1..current.len() {
            if current[i] > current[best] {
                best = i;
            }
        }
        current[best] -= total;
        schedule.push(best);
    }
    Some(schedule)
}

fn pick_weighted_step(
    iter: u64,
    schedule: &Option<Vec<usize>>,
    cumulative: &[u64],
    total: u64,
) -> usize {
    if let Some(sched) = schedule {
        return sched[(iter as usize) % sched.len()];
    }
    let slot = ((iter.wrapping_mul(2_654_435_761)) & 0xffff_ffff) % total.max(1);
    for (i, &c) in cumulative.iter().enumerate() {
        if slot < c {
            return i;
        }
    }
    cumulative.len().saturating_sub(1)
}

#[derive(Debug, Clone)]
pub enum ServerTelemetrySource {
    DirectPrometheus {
        base_url: String,
        namespace: Option<String>,
        container: Option<String>,
        cluster: Option<String>,
        cpu_limit_cores: Option<f64>,
        memory_limit_mib: Option<f64>,
        replicas: Option<i64>,
    },
    KubePrometheus {
        args: Box<crate::cluster::CollectArgs>,
        proxy_base: String,
        container: String,
        cpu_limit_cores: Option<f64>,
        memory_limit_mib: Option<f64>,
        replicas: Option<i64>,
    },
}

impl ServerTelemetrySource {
    pub fn source_label(&self) -> &'static str {
        match self {
            Self::DirectPrometheus { .. } => "prometheus-direct",
            Self::KubePrometheus { .. } => "prometheus-kube-proxy",
        }
    }

    pub fn metadata_json(&self) -> Value {
        let (cpu_lim, mem_lim, reps) = match self {
            Self::DirectPrometheus {
                cpu_limit_cores,
                memory_limit_mib,
                replicas,
                ..
            }
            | Self::KubePrometheus {
                cpu_limit_cores,
                memory_limit_mib,
                replicas,
                ..
            } => (*cpu_limit_cores, *memory_limit_mib, *replicas),
        };
        json!({
            "source": self.source_label(),
            "replicas": reps,
            "limits_per_replica": {
                "cpu": cpu_lim,
                "memory": mem_lim,
            }
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct ServerTelemetrySample {
    pub ts: i64,
    pub host_cpu_ratio: Option<f64>,
    pub pod_cpu_cores: Option<f64>,
    pub pod_cpu_ratio: Option<f64>,
    pub pod_memory_mib: Option<f64>,
    pub pod_memory_ratio: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ServerBackpressureGuard {
    pub max_host_cpu_ratio: Option<f64>,
    pub max_pod_memory_ratio: Option<f64>,
    pub poll_interval_seconds: f64,
    pub source: ServerTelemetrySource,
}

fn parse_prom_instant_max(body: &Value) -> Option<f64> {
    if body.get("status").and_then(|v| v.as_str()) != Some("success") {
        return None;
    }
    let results = body
        .get("data")
        .and_then(|d| d.get("result"))
        .and_then(|v| v.as_array())?;
    let mut max_val: Option<f64> = None;
    for item in results {
        let raw = item
            .get("value")
            .and_then(|v| v.as_array())
            .and_then(|a| a.get(1));
        let parsed = raw.and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
        });
        if let Some(n) = parsed {
            if n.is_finite() {
                max_val = Some(max_val.map_or(n, |cur| cur.max(n)));
            }
        }
    }
    max_val
}

async fn query_prom_instant_scalar(source: &ServerTelemetrySource, expr: &str) -> Option<f64> {
    let qs = form_urlencoded::Serializer::new(String::new())
        .append_pair("query", expr)
        .finish();
    match source {
        ServerTelemetrySource::DirectPrometheus { base_url, .. } => {
            let url = format!("{}/api/v1/query?{qs}", base_url.trim_end_matches('/'));
            let resp = send_timed_http("GET", &url, &[], None, Duration::from_secs(5)).await;
            if resp.status != Some(200) {
                return None;
            }
            let body: Value = serde_json::from_slice(&resp.body).ok()?;
            parse_prom_instant_max(&body)
        }
        ServerTelemetrySource::KubePrometheus {
            args, proxy_base, ..
        } => {
            let args_cl = (**args).clone();
            let path = format!("{proxy_base}/query?{qs}");
            let body = tokio::task::spawn_blocking(move || {
                crate::cluster::kubectl_get_raw(&args_cl, &path, "Prometheus instant guard")
            })
            .await
            .ok()?
            .ok()?;
            parse_prom_instant_max(&body)
        }
    }
}

pub async fn poll_server_telemetry(
    source: &ServerTelemetrySource,
) -> Option<ServerTelemetrySample> {
    let (ns, ctr, cluster, cpu_lim, mem_lim, replicas) = match source {
        ServerTelemetrySource::DirectPrometheus {
            namespace,
            container,
            cluster,
            cpu_limit_cores,
            memory_limit_mib,
            replicas,
            ..
        } => (
            namespace.as_deref(),
            container.as_deref(),
            cluster.as_deref(),
            *cpu_limit_cores,
            *memory_limit_mib,
            *replicas,
        ),
        ServerTelemetrySource::KubePrometheus {
            args,
            container,
            cpu_limit_cores,
            memory_limit_mib,
            replicas,
            ..
        } => (
            Some(args.namespace.as_str()),
            Some(container.as_str()),
            args.cluster.as_deref(),
            *cpu_limit_cores,
            *memory_limit_mib,
            *replicas,
        ),
    };

    let cluster_sel = cluster
        .map(|c| format!(",cluster=\"{c}\""))
        .unwrap_or_default();
    let host_expr = format!(
        "max(1 - avg by(instance)(rate(node_cpu_seconds_total{{mode=\"idle\"{cluster_sel}}}[150s])))"
    );

    let mut pod_labels = Vec::new();
    if let Some(n) = ns {
        pod_labels.push(format!("namespace=\"{n}\""));
    }
    if let Some(c) = ctr {
        pod_labels.push(format!("container=\"{c}\""));
    } else {
        pod_labels.push("container!=\"\",container!=\"POD\"".into());
    }
    if let Some(cl) = cluster {
        pod_labels.push(format!("cluster=\"{cl}\""));
    }
    let pod_sel = pod_labels.join(",");

    let pod_mem_ratio_expr = format!(
        "max(sum by(pod)(container_memory_working_set_bytes{{{pod_sel}}}) / sum by(pod)(kube_pod_container_resource_limits{{{pod_sel},resource=\"memory\"}}))"
    );
    let pod_cpu_expr = format!("sum(rate(container_cpu_usage_seconds_total{{{pod_sel}}}[150s]))");
    let pod_mem_mib_expr =
        format!("sum(container_memory_working_set_bytes{{{pod_sel}}}) / 1048576");

    let (host_cpu_ratio, mut pod_memory_ratio, pod_cpu_cores, pod_memory_mib) = tokio::join!(
        query_prom_instant_scalar(source, &host_expr),
        query_prom_instant_scalar(source, &pod_mem_ratio_expr),
        query_prom_instant_scalar(source, &pod_cpu_expr),
        query_prom_instant_scalar(source, &pod_mem_mib_expr),
    );

    let rep_count = replicas.unwrap_or(1).max(1) as f64;
    if pod_memory_ratio.is_none() {
        if let (Some(mib), Some(lim_mib)) = (pod_memory_mib, mem_lim) {
            if lim_mib > 0.0 {
                pod_memory_ratio = Some((mib / (lim_mib * rep_count)).clamp(0.0, 2.0));
            }
        }
    }
    let pod_cpu_ratio = match (pod_cpu_cores, cpu_lim) {
        (Some(cores), Some(lim)) if lim > 0.0 => Some((cores / (lim * rep_count)).clamp(0.0, 4.0)),
        _ => None,
    };

    if host_cpu_ratio.is_none()
        && pod_memory_ratio.is_none()
        && pod_cpu_cores.is_none()
        && pod_memory_mib.is_none()
    {
        return None;
    }

    Some(ServerTelemetrySample {
        ts: unix_secs_i64(),
        host_cpu_ratio: host_cpu_ratio.map(|v| (v.clamp(0.0, 1.0) * 10000.0).round() / 10000.0),
        pod_cpu_cores: pod_cpu_cores.map(|v| (v.max(0.0) * 10000.0).round() / 10000.0),
        pod_cpu_ratio: pod_cpu_ratio.map(|v| (v * 10000.0).round() / 10000.0),
        pod_memory_mib: pod_memory_mib.map(|v| (v.max(0.0) * 100.0).round() / 100.0),
        pod_memory_ratio: pod_memory_ratio.map(|v| (v.max(0.0) * 10000.0).round() / 10000.0),
    })
}

#[derive(Debug, Clone)]
pub struct RunPolicy {
    pub max_error_rate: Option<f64>,
    pub max_stale_seconds: Option<f64>,
    pub max_p95_latency_ms: Option<f64>,
    pub max_terminal_failure_rate: Option<f64>,
    pub stop_file: Option<PathBuf>,
    pub poll_interval: f64,
    pub min_latency_samples: usize,
    pub keep_alive: bool,
    pub trace_w3c: bool,
    pub runtime_params: BTreeMap<String, String>,
    pub server_guard: Option<ServerBackpressureGuard>,
    pub show_progress: bool,
    pub shard: Option<ShardSpec>,
    pub run_group: Option<String>,
    pub ca_cert: Option<PathBuf>,
    pub warmup: bool,
}

impl Default for RunPolicy {
    fn default() -> Self {
        Self {
            max_error_rate: None,
            max_stale_seconds: None,
            max_p95_latency_ms: None,
            max_terminal_failure_rate: None,
            stop_file: None,
            poll_interval: 1.0,
            min_latency_samples: 20,
            keep_alive: true,
            trace_w3c: true,
            runtime_params: BTreeMap::new(),
            server_guard: None,
            show_progress: false,
            shard: None,
            run_group: None,
            ca_cert: None,
            warmup: false,
        }
    }
}

const MAX_RUNTIME_PARAMS: usize = 32;
const SENSITIVE_PARAM_SUBSTRINGS: [&str; 12] = [
    "password",
    "passwd",
    "secret",
    "token",
    "apikey",
    "api_key",
    "auth",
    "cookie",
    "credential",
    "private",
    "bearer",
    "session",
];

pub fn validate_runtime_param(raw: &str) -> std::result::Result<(String, String), String> {
    let Some((k_raw, v_raw)) = raw.split_once('=') else {
        return Err("runtime parameter must use KEY=VALUE format".into());
    };
    let key = k_raw.trim();
    let val = v_raw.trim();
    if key.is_empty() || key.len() > 64 {
        return Err("runtime parameter key must be 1..64 characters".into());
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
    {
        return Err("runtime parameter key may only contain [A-Za-z0-9._-/]".into());
    }
    let key_lower = key.to_ascii_lowercase();
    if SENSITIVE_PARAM_SUBSTRINGS
        .iter()
        .any(|s| key_lower.contains(s))
    {
        return Err(
            "runtime parameter key looks sensitive; never record secrets in LoadCompass artifacts"
                .into(),
        );
    }
    if val.is_empty() || val.len() > 64 {
        return Err("runtime parameter value must be 1..64 characters".into());
    }
    if val.chars().any(|c| c.is_control())
        || val.contains("://")
        || val.to_ascii_lowercase().starts_with("bearer ")
    {
        return Err(
            "runtime parameter value must be a short sanitized scalar without URLs or credentials"
                .into(),
        );
    }
    Ok((key.to_string(), val.to_string()))
}

pub fn collect_runtime_params(
    pairs: &[(String, String)],
) -> std::result::Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for (k, v) in pairs {
        let (vk, vv) = validate_runtime_param(&format!("{k}={v}"))?;
        map.insert(vk, vv);
        if map.len() > MAX_RUNTIME_PARAMS {
            return Err(format!(
                "too many runtime parameters (max {MAX_RUNTIME_PARAMS})"
            ));
        }
    }
    Ok(map)
}

fn new_w3c_traceparent() -> (String, String) {
    let trace_id = Uuid::new_v4().simple().to_string();
    let span_hex = Uuid::new_v4().simple().to_string();
    let span_id = &span_hex[..16];
    let header = format!("00-{trace_id}-{span_id}-01");
    (trace_id, header)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PoolKey {
    is_https: bool,
    host: String,
    port: u16,
}

struct PooledConn {
    sender: http1::SendRequest<Full<Bytes>>,
    last_used: Instant,
}

type H3Sender = h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>;

/// Thread-safe HTTP/1.1 Keep-Alive, HTTP/2 multiplexed, and HTTP/3 (QUIC) connection pool keyed by origin.
#[derive(Clone)]
pub struct HttpConnPool {
    inner: Arc<Mutex<HashMap<PoolKey, Vec<PooledConn>>>>,
    h2_inner: Arc<Mutex<HashMap<PoolKey, http2::SendRequest<Full<Bytes>>>>>,
    h3_inner: Arc<Mutex<HashMap<PoolKey, H3Sender>>>,
    h3_ep_v4: Arc<Mutex<Option<quinn::Endpoint>>>,
    h3_ep_v6: Arc<Mutex<Option<quinn::Endpoint>>>,
    tls: TlsContext,
    max_idle_per_origin: usize,
    idle_ttl: Duration,
}

impl HttpConnPool {
    pub fn new(max_idle_per_origin: usize, idle_ttl: Duration) -> Self {
        Self::with_tls(max_idle_per_origin, idle_ttl, TlsContext::default_shared())
    }

    pub fn with_tls(max_idle_per_origin: usize, idle_ttl: Duration, tls: TlsContext) -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            h2_inner: Arc::new(Mutex::new(HashMap::new())),
            h3_inner: Arc::new(Mutex::new(HashMap::new())),
            h3_ep_v4: Arc::new(Mutex::new(None)),
            h3_ep_v6: Arc::new(Mutex::new(None)),
            tls,
            max_idle_per_origin: max_idle_per_origin.max(1),
            idle_ttl,
        }
    }

    pub fn tls(&self) -> &TlsContext {
        &self.tls
    }

    fn take(&self, key: &PoolKey) -> Option<http1::SendRequest<Full<Bytes>>> {
        let mut map = self.inner.lock().unwrap();
        let list = map.get_mut(key)?;
        while let Some(conn) = list.pop() {
            if conn.last_used.elapsed() <= self.idle_ttl && !conn.sender.is_closed() {
                return Some(conn.sender);
            }
        }
        None
    }

    fn put(&self, key: PoolKey, sender: http1::SendRequest<Full<Bytes>>) {
        if sender.is_closed() {
            return;
        }
        let mut map = self.inner.lock().unwrap();
        let list = map.entry(key).or_default();
        list.retain(|c| c.last_used.elapsed() <= self.idle_ttl && !c.sender.is_closed());
        if list.len() < self.max_idle_per_origin {
            list.push(PooledConn {
                sender,
                last_used: Instant::now(),
            });
        }
    }

    fn get_h2(&self, key: &PoolKey) -> Option<http2::SendRequest<Full<Bytes>>> {
        let mut map = self.h2_inner.lock().unwrap();
        if let Some(sender) = map.get(key) {
            if !sender.is_closed() {
                return Some(sender.clone());
            }
            map.remove(key);
        }
        None
    }

    fn put_h2(&self, key: PoolKey, sender: http2::SendRequest<Full<Bytes>>) {
        if sender.is_closed() {
            return;
        }
        let mut map = self.h2_inner.lock().unwrap();
        map.insert(key, sender);
    }

    fn drop_h2(&self, key: &PoolKey) {
        let mut map = self.h2_inner.lock().unwrap();
        map.remove(key);
    }

    fn get_h3(&self, key: &PoolKey) -> Option<H3Sender> {
        let map = self.h3_inner.lock().unwrap();
        map.get(key).cloned()
    }

    fn put_h3(&self, key: PoolKey, sender: H3Sender) {
        let mut map = self.h3_inner.lock().unwrap();
        map.insert(key, sender);
    }

    fn drop_h3(&self, key: &PoolKey) {
        let mut map = self.h3_inner.lock().unwrap();
        map.remove(key);
    }

    fn get_or_init_h3_endpoint(&self, is_v6: bool) -> std::result::Result<quinn::Endpoint, String> {
        let slot = if is_v6 {
            &self.h3_ep_v6
        } else {
            &self.h3_ep_v4
        };
        let mut guard = slot.lock().unwrap();
        if let Some(ep) = guard.as_ref() {
            return Ok(ep.clone());
        }
        let bind_addr = if is_v6 {
            SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
        } else {
            SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
        };
        let mut ep = quinn::Endpoint::client(bind_addr).map_err(|e| format!("quic_bind:{e}"))?;
        ep.set_default_client_config(self.tls.h3_client_config());
        *guard = Some(ep.clone());
        Ok(ep)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SseStreamStats {
    pub events: u64,
    pub ttft_ms: Option<f64>,
    pub completed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct WsExchangeStats {
    pub messages_sent: u64,
    pub messages_received: u64,
    pub rtt_ms: Option<f64>,
    pub completed: bool,
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: Option<u16>,
    pub grpc_status: Option<i32>,
    pub grpc_message: Option<String>,
    pub body: Vec<u8>,
    pub blocked_ms: f64,
    pub connecting_ms: f64,
    pub tls_ms: f64,
    pub sending_ms: f64,
    pub waiting_ms: f64,
    pub receiving_ms: f64,
    pub duration_ms: f64,
    pub error: Option<String>,
}

/// Dispatch a timed request over `"http1"`, `"http2"`, `"http3"`, or `"grpc"` while preserving
/// exact microsecond phase timing, connection pooling/multiplexing, and zero redirects.
pub async fn send_timed_http_protocol(
    protocol: &str,
    method_str: &str,
    full_url: &str,
    headers: &[(String, String)],
    body_bytes: Option<Vec<u8>>,
    timeout: Duration,
    pool: Option<&HttpConnPool>,
) -> HttpResponse {
    let default_tls = if pool.is_none() {
        Some(TlsContext::default_shared())
    } else {
        None
    };
    let tls = pool
        .map(|p| p.tls())
        .unwrap_or_else(|| default_tls.as_ref().unwrap());
    send_timed_http_protocol_with_tls(
        protocol, method_str, full_url, headers, body_bytes, timeout, pool, tls,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn send_timed_http_protocol_with_tls(
    protocol: &str,
    method_str: &str,
    full_url: &str,
    headers: &[(String, String)],
    body_bytes: Option<Vec<u8>>,
    timeout: Duration,
    pool: Option<&HttpConnPool>,
    tls: &TlsContext,
) -> HttpResponse {
    match protocol {
        "http3" => {
            let t_start = Instant::now();
            let res = tokio::time::timeout(
                timeout,
                send_timed_http3_inner(
                    method_str, full_url, headers, body_bytes, t_start, pool, tls,
                ),
            )
            .await;
            match res {
                Ok(resp) => resp,
                Err(_) => HttpResponse {
                    status: None,
                    grpc_status: None,
                    grpc_message: None,
                    body: Vec::new(),
                    blocked_ms: 0.0,
                    connecting_ms: 0.0,
                    tls_ms: 0.0,
                    sending_ms: 0.0,
                    waiting_ms: 0.0,
                    receiving_ms: 0.0,
                    duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    error: Some("timeout".into()),
                },
            }
        }
        "http2" | "grpc" => {
            let is_grpc = protocol == "grpc";
            let t_start = Instant::now();
            let res = tokio::time::timeout(
                timeout,
                send_timed_http2_inner(
                    method_str, full_url, headers, body_bytes, is_grpc, t_start, pool, tls,
                ),
            )
            .await;
            match res {
                Ok(resp) => resp,
                Err(_) => HttpResponse {
                    status: None,
                    grpc_status: None,
                    grpc_message: None,
                    body: Vec::new(),
                    blocked_ms: 0.0,
                    connecting_ms: 0.0,
                    tls_ms: 0.0,
                    sending_ms: 0.0,
                    waiting_ms: 0.0,
                    receiving_ms: 0.0,
                    duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    error: Some("timeout".into()),
                },
            }
        }
        _ => {
            send_timed_http_with_pool_and_tls(
                method_str, full_url, headers, body_bytes, timeout, pool, tls,
            )
            .await
        }
    }
}

/// Low-level HTTP/1.1 request with exact microsecond phase timing & zero redirects (short connection).
pub async fn send_timed_http(
    method_str: &str,
    full_url: &str,
    headers: &[(String, String)],
    body_bytes: Option<Vec<u8>>,
    timeout: Duration,
) -> HttpResponse {
    send_timed_http_with_pool(method_str, full_url, headers, body_bytes, timeout, None).await
}

/// Low-level HTTP/1.1 request with exact microsecond phase timing, zero redirects,
/// and optional Keep-Alive connection reuse via `HttpConnPool`.
pub async fn send_timed_http_with_pool(
    method_str: &str,
    full_url: &str,
    headers: &[(String, String)],
    body_bytes: Option<Vec<u8>>,
    timeout: Duration,
    pool: Option<&HttpConnPool>,
) -> HttpResponse {
    let default_tls = if pool.is_none() {
        Some(TlsContext::default_shared())
    } else {
        None
    };
    let tls = pool
        .map(|p| p.tls())
        .unwrap_or_else(|| default_tls.as_ref().unwrap());
    send_timed_http_with_pool_and_tls(
        method_str, full_url, headers, body_bytes, timeout, pool, tls,
    )
    .await
}

async fn send_timed_http_with_pool_and_tls(
    method_str: &str,
    full_url: &str,
    headers: &[(String, String)],
    body_bytes: Option<Vec<u8>>,
    timeout: Duration,
    pool: Option<&HttpConnPool>,
    tls: &TlsContext,
) -> HttpResponse {
    let t_start = Instant::now();
    let res = tokio::time::timeout(
        timeout,
        send_timed_http_inner(
            method_str, full_url, headers, body_bytes, t_start, pool, tls,
        ),
    )
    .await;
    match res {
        Ok(resp) => resp,
        Err(_) => HttpResponse {
            status: None,
            grpc_status: None,
            grpc_message: None,
            body: Vec::new(),
            blocked_ms: 0.0,
            connecting_ms: 0.0,
            tls_ms: 0.0,
            sending_ms: 0.0,
            waiting_ms: 0.0,
            receiving_ms: 0.0,
            duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
            error: Some("timeout".into()),
        },
    }
}

fn build_http1_request(
    method: &Method,
    uri: &Uri,
    host_header: &str,
    headers: &[(String, String)],
    payload: Bytes,
    keep_alive: bool,
) -> Option<Request<Full<Bytes>>> {
    let mut req_builder = Request::builder()
        .method(method.clone())
        .uri(uri.clone())
        .header(http::header::HOST, host_header)
        .header(
            http::header::USER_AGENT,
            concat!("LoadCompass/", env!("CARGO_PKG_VERSION")),
        )
        .header(
            http::header::CONNECTION,
            if keep_alive { "keep-alive" } else { "close" },
        );
    for (k, v) in headers {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            req_builder = req_builder.header(hn, hv);
        }
    }
    req_builder.body(Full::new(payload)).ok()
}

fn response_wants_close(resp: &hyper::Response<hyper::body::Incoming>) -> bool {
    let mut has_keep_alive = false;
    for val in resp.headers().get_all(http::header::CONNECTION) {
        if let Ok(s) = val.to_str() {
            for token in s.split(',') {
                let t = token.trim().to_ascii_lowercase();
                if t == "close" {
                    return true;
                }
                if t == "keep-alive" {
                    has_keep_alive = true;
                }
            }
        }
    }
    resp.version() < http::Version::HTTP_11 && !has_keep_alive
}

fn is_idempotent_read(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

async fn send_timed_http_inner(
    method_str: &str,
    full_url: &str,
    headers: &[(String, String)],
    body_bytes: Option<Vec<u8>>,
    t_start: Instant,
    pool: Option<&HttpConnPool>,
    tls: &TlsContext,
) -> HttpResponse {
    let err_resp = |msg: String, conn: f64, tls: f64| HttpResponse {
        status: None,
        grpc_status: None,
        grpc_message: None,
        body: Vec::new(),
        blocked_ms: 0.0,
        connecting_ms: conn,
        tls_ms: tls,
        sending_ms: 0.0,
        waiting_ms: 0.0,
        receiving_ms: 0.0,
        duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
        error: Some(msg),
    };

    let Ok(parsed) = Url::parse(full_url) else {
        return err_resp("invalid_url".into(), 0.0, 0.0);
    };
    let is_https = parsed.scheme() == "https";
    let Some(host_raw) = parsed.host_str() else {
        return err_resp("missing_host".into(), 0.0, 0.0);
    };
    let host_clean = host_raw.trim_matches(|c| c == '[' || c == ']').to_string();
    let port = parsed
        .port_or_known_default()
        .unwrap_or(if is_https { 443 } else { 80 });
    let host_header = match parsed.port() {
        Some(p) => format!("{host_raw}:{p}"),
        None => host_raw.to_string(),
    };
    let path_and_query = match parsed.query() {
        Some(q) => format!("{}?{}", parsed.path(), q),
        None => parsed.path().to_string(),
    };
    let Ok(uri) = path_and_query.parse::<Uri>() else {
        return err_resp("invalid_uri".into(), 0.0, 0.0);
    };
    let Ok(method) = Method::from_bytes(method_str.as_bytes()) else {
        return err_resp("invalid_method".into(), 0.0, 0.0);
    };

    let payload = body_bytes.map(Bytes::from).unwrap_or_default();
    let keep_alive = pool.is_some();
    let pool_key = PoolKey {
        is_https,
        host: host_clean.clone(),
        port,
    };

    // 0. Try reusing an idle pooled HTTP/1.1 Keep-Alive connection first
    if let Some(p) = pool {
        while let Some(mut sender) = p.take(&pool_key) {
            if sender.ready().await.is_err() {
                continue;
            }
            let Some(request) =
                build_http1_request(&method, &uri, &host_header, headers, payload.clone(), true)
            else {
                return err_resp("request_build_failed".into(), 0.0, 0.0);
            };
            let (resp, reusable, stale_closed) =
                execute_http1(&mut sender, request, t_start, 0.0, 0.0, true).await;
            if stale_closed && is_idempotent_read(&method) {
                // Server closed an idle Keep-Alive connection right as we wrote; redial once.
                break;
            }
            if reusable && !sender.is_closed() {
                p.put(pool_key, sender);
            }
            return resp;
        }
    }

    // 1. Dial fresh TCP connection
    let t_conn0 = Instant::now();
    let tcp = match TcpStream::connect((host_clean.as_str(), port)).await {
        Ok(s) => s,
        Err(e) => {
            return err_resp(
                format!("connect:{e}"),
                t_conn0.elapsed().as_secs_f64() * 1000.0,
                0.0,
            )
        }
    };
    let _ = tcp.set_nodelay(true);
    let connecting_ms = t_conn0.elapsed().as_secs_f64() * 1000.0;

    // 2. Optional TLS handshake (rustls) + HTTP/1.1 handshake
    let (mut sender, tls_ms) = if is_https {
        let t_tls0 = Instant::now();
        let server_name = match parse_server_name(&host_clean) {
            Ok(sn) => sn,
            Err(e) => return err_resp(e, connecting_ms, 0.0),
        };
        let tls_stream = match tls.h1_connector().connect(server_name, tcp).await {
            Ok(s) => s,
            Err(e) => {
                return err_resp(
                    format!("tls:{e}"),
                    connecting_ms,
                    t_tls0.elapsed().as_secs_f64() * 1000.0,
                )
            }
        };
        let tls_ms = t_tls0.elapsed().as_secs_f64() * 1000.0;
        let io = TokioIo::new(tls_stream);
        let Ok((sender, conn)) = http1::handshake(io).await else {
            return err_resp("http_handshake".into(), connecting_ms, tls_ms);
        };
        tokio::spawn(async move {
            let _ = conn.await;
        });
        (sender, tls_ms)
    } else {
        let io = TokioIo::new(tcp);
        let Ok((sender, conn)) = http1::handshake(io).await else {
            return err_resp("http_handshake".into(), connecting_ms, 0.0);
        };
        tokio::spawn(async move {
            let _ = conn.await;
        });
        (sender, 0.0)
    };

    if sender.ready().await.is_err() {
        return err_resp("http_not_ready".into(), connecting_ms, tls_ms);
    }
    let Some(request) =
        build_http1_request(&method, &uri, &host_header, headers, payload, keep_alive)
    else {
        return err_resp("request_build_failed".into(), connecting_ms, tls_ms);
    };
    let (resp, reusable, _) = execute_http1(
        &mut sender,
        request,
        t_start,
        connecting_ms,
        tls_ms,
        keep_alive,
    )
    .await;
    if let Some(p) = pool {
        if reusable && !sender.is_closed() {
            p.put(pool_key, sender);
        }
    }
    resp
}

async fn execute_http1(
    sender: &mut http1::SendRequest<Full<Bytes>>,
    request: Request<Full<Bytes>>,
    t_start: Instant,
    connecting_ms: f64,
    tls_ms: f64,
    keep_alive: bool,
) -> (HttpResponse, bool, bool) {
    let t_wait0 = Instant::now();
    let resp = match sender.send_request(request).await {
        Ok(r) => r,
        Err(e) => {
            let stale_closed = e.is_closed() || e.is_incomplete_message();
            return (
                HttpResponse {
                    status: None,
                    grpc_status: None,
                    grpc_message: None,
                    body: Vec::new(),
                    blocked_ms: 0.0,
                    connecting_ms,
                    tls_ms,
                    sending_ms: 0.0,
                    waiting_ms: t_wait0.elapsed().as_secs_f64() * 1000.0,
                    receiving_ms: 0.0,
                    duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    error: Some(format!("http:{e}")),
                },
                false,
                stale_closed,
            );
        }
    };
    let waiting_ms = t_wait0.elapsed().as_secs_f64() * 1000.0;
    let status = resp.status().as_u16();
    let server_close = response_wants_close(&resp);
    let t_recv0 = Instant::now();
    let body = match resp.into_body().collect().await {
        Ok(collected) => collected.to_bytes().to_vec(),
        Err(e) => {
            return (
                HttpResponse {
                    status: Some(status),
                    grpc_status: None,
                    grpc_message: None,
                    body: Vec::new(),
                    blocked_ms: 0.0,
                    connecting_ms,
                    tls_ms,
                    sending_ms: 0.0,
                    waiting_ms,
                    receiving_ms: t_recv0.elapsed().as_secs_f64() * 1000.0,
                    duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    error: Some(format!("body:{e}")),
                },
                false,
                false,
            );
        }
    };
    let receiving_ms = t_recv0.elapsed().as_secs_f64() * 1000.0;
    let reusable = keep_alive && !server_close;
    (
        HttpResponse {
            status: Some(status),
            grpc_status: None,
            grpc_message: None,
            body,
            blocked_ms: 0.0,
            connecting_ms,
            tls_ms,
            sending_ms: 0.0,
            waiting_ms,
            receiving_ms,
            duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
            error: None,
        },
        reusable,
        false,
    )
}

fn build_http2_request(
    method: &Method,
    full_uri: &Uri,
    headers: &[(String, String)],
    payload: Bytes,
    is_grpc: bool,
) -> Option<Request<Full<Bytes>>> {
    let mut req_builder = Request::builder()
        .version(http::Version::HTTP_2)
        .method(method.clone())
        .uri(full_uri.clone())
        .header(
            http::header::USER_AGENT,
            concat!("LoadCompass/", env!("CARGO_PKG_VERSION")),
        );
    if is_grpc {
        req_builder = req_builder.header(http::header::TE, "trailers");
    }
    for (k, v) in headers {
        // RFC 9113 forbids connection-specific headers on HTTP/2 requests.
        if k.eq_ignore_ascii_case("connection")
            || k.eq_ignore_ascii_case("keep-alive")
            || k.eq_ignore_ascii_case("transfer-encoding")
            || k.eq_ignore_ascii_case("upgrade")
            || k.eq_ignore_ascii_case("host")
            || (is_grpc && k.eq_ignore_ascii_case("te"))
        {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            req_builder = req_builder.header(hn, hv);
        }
    }
    req_builder.body(Full::new(payload)).ok()
}

#[allow(clippy::too_many_arguments)]
async fn send_timed_http2_inner(
    method_str: &str,
    full_url: &str,
    headers: &[(String, String)],
    body_bytes: Option<Vec<u8>>,
    is_grpc: bool,
    t_start: Instant,
    pool: Option<&HttpConnPool>,
    tls: &TlsContext,
) -> HttpResponse {
    let err_resp = |msg: String, conn: f64, tls: f64| HttpResponse {
        status: None,
        grpc_status: None,
        grpc_message: None,
        body: Vec::new(),
        blocked_ms: 0.0,
        connecting_ms: conn,
        tls_ms: tls,
        sending_ms: 0.0,
        waiting_ms: 0.0,
        receiving_ms: 0.0,
        duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
        error: Some(msg),
    };

    let Ok(parsed) = Url::parse(full_url) else {
        return err_resp("invalid_url".into(), 0.0, 0.0);
    };
    let is_https = parsed.scheme() == "https";
    let Some(host_raw) = parsed.host_str() else {
        return err_resp("missing_host".into(), 0.0, 0.0);
    };
    let host_clean = host_raw.trim_matches(|c| c == '[' || c == ']').to_string();
    let port = parsed
        .port_or_known_default()
        .unwrap_or(if is_https { 443 } else { 80 });
    let Ok(full_uri) = full_url.parse::<Uri>() else {
        return err_resp("invalid_uri".into(), 0.0, 0.0);
    };
    let Ok(method) = Method::from_bytes(method_str.as_bytes()) else {
        return err_resp("invalid_method".into(), 0.0, 0.0);
    };

    let payload = body_bytes.map(Bytes::from).unwrap_or_default();
    let pool_key = PoolKey {
        is_https,
        host: host_clean.clone(),
        port,
    };

    // 0. Reuse an active multiplexed HTTP/2 connection if pooled
    if let Some(p) = pool {
        if let Some(mut sender) = p.get_h2(&pool_key) {
            if sender.ready().await.is_ok() {
                let Some(request) =
                    build_http2_request(&method, &full_uri, headers, payload.clone(), is_grpc)
                else {
                    return err_resp("request_build_failed".into(), 0.0, 0.0);
                };
                let (resp, stale_closed) =
                    execute_http2(&mut sender, request, is_grpc, t_start, 0.0, 0.0).await;
                if !stale_closed {
                    return resp;
                }
                p.drop_h2(&pool_key);
                if !is_idempotent_read(&method) && !is_grpc {
                    return resp;
                }
            } else {
                p.drop_h2(&pool_key);
            }
        }
    }

    // 1. Dial fresh TCP connection
    let t_conn0 = Instant::now();
    let tcp = match TcpStream::connect((host_clean.as_str(), port)).await {
        Ok(s) => s,
        Err(e) => {
            return err_resp(
                format!("connect:{e}"),
                t_conn0.elapsed().as_secs_f64() * 1000.0,
                0.0,
            )
        }
    };
    let _ = tcp.set_nodelay(true);
    let connecting_ms = t_conn0.elapsed().as_secs_f64() * 1000.0;

    // 2. TLS (rustls ALPN h2) or h2c prior-knowledge HTTP/2 handshake
    let (mut sender, tls_ms) = if is_https {
        let t_tls0 = Instant::now();
        let server_name = match parse_server_name(&host_clean) {
            Ok(sn) => sn,
            Err(e) => return err_resp(e, connecting_ms, 0.0),
        };
        let tls_stream = match tls.h2_connector().connect(server_name, tcp).await {
            Ok(s) => s,
            Err(e) => {
                return err_resp(
                    format!("tls:{e}"),
                    connecting_ms,
                    t_tls0.elapsed().as_secs_f64() * 1000.0,
                )
            }
        };
        let tls_ms = t_tls0.elapsed().as_secs_f64() * 1000.0;
        let io = TokioIo::new(tls_stream);
        let Ok((sender, conn)) = http2::handshake(TokioExecutor::new(), io).await else {
            return err_resp("http2_handshake".into(), connecting_ms, tls_ms);
        };
        tokio::spawn(async move {
            let _ = conn.await;
        });
        (sender, tls_ms)
    } else {
        let io = TokioIo::new(tcp);
        let Ok((sender, conn)) = http2::handshake(TokioExecutor::new(), io).await else {
            return err_resp("http2_handshake".into(), connecting_ms, 0.0);
        };
        tokio::spawn(async move {
            let _ = conn.await;
        });
        (sender, 0.0)
    };

    if sender.ready().await.is_err() {
        return err_resp("http2_not_ready".into(), connecting_ms, tls_ms);
    }
    if let Some(p) = pool {
        p.put_h2(pool_key, sender.clone());
    }
    let Some(request) = build_http2_request(&method, &full_uri, headers, payload, is_grpc) else {
        return err_resp("request_build_failed".into(), connecting_ms, tls_ms);
    };
    let (resp, _) = execute_http2(
        &mut sender,
        request,
        is_grpc,
        t_start,
        connecting_ms,
        tls_ms,
    )
    .await;
    resp
}

async fn execute_http2(
    sender: &mut http2::SendRequest<Full<Bytes>>,
    request: Request<Full<Bytes>>,
    is_grpc: bool,
    t_start: Instant,
    connecting_ms: f64,
    tls_ms: f64,
) -> (HttpResponse, bool) {
    let t_wait0 = Instant::now();
    let resp = match sender.send_request(request).await {
        Ok(r) => r,
        Err(e) => {
            let stale_closed = e.is_closed() || e.is_incomplete_message();
            return (
                HttpResponse {
                    status: None,
                    grpc_status: None,
                    grpc_message: None,
                    body: Vec::new(),
                    blocked_ms: 0.0,
                    connecting_ms,
                    tls_ms,
                    sending_ms: 0.0,
                    waiting_ms: t_wait0.elapsed().as_secs_f64() * 1000.0,
                    receiving_ms: 0.0,
                    duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    error: Some(format!("http2:{e}")),
                },
                stale_closed,
            );
        }
    };
    let waiting_ms = t_wait0.elapsed().as_secs_f64() * 1000.0;
    let status = resp.status().as_u16();
    let resp_headers = resp.headers().clone();
    let t_recv0 = Instant::now();
    let collected = match resp.into_body().collect().await {
        Ok(c) => c,
        Err(e) => {
            return (
                HttpResponse {
                    status: Some(status),
                    grpc_status: None,
                    grpc_message: None,
                    body: Vec::new(),
                    blocked_ms: 0.0,
                    connecting_ms,
                    tls_ms,
                    sending_ms: 0.0,
                    waiting_ms,
                    receiving_ms: t_recv0.elapsed().as_secs_f64() * 1000.0,
                    duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    error: Some(format!("body:{e}")),
                },
                false,
            );
        }
    };
    let receiving_ms = t_recv0.elapsed().as_secs_f64() * 1000.0;
    let trailers = collected.trailers().cloned();
    let raw_bytes = collected.to_bytes().to_vec();

    if is_grpc {
        let grpc_status = crate::grpc::extract_grpc_status(&resp_headers, trailers.as_ref());
        let grpc_message = crate::grpc::extract_grpc_message(&resp_headers, trailers.as_ref());
        let (body, frame_err) = match crate::grpc::decode_grpc_frame(&raw_bytes) {
            Ok(decoded) => (decoded, None),
            Err(e) => (Vec::new(), Some(format!("grpc_frame:{e}"))),
        };
        return (
            HttpResponse {
                status: Some(status),
                grpc_status,
                grpc_message,
                body,
                blocked_ms: 0.0,
                connecting_ms,
                tls_ms,
                sending_ms: 0.0,
                waiting_ms,
                receiving_ms,
                duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                error: frame_err,
            },
            false,
        );
    }

    (
        HttpResponse {
            status: Some(status),
            grpc_status: None,
            grpc_message: None,
            body: raw_bytes,
            blocked_ms: 0.0,
            connecting_ms,
            tls_ms,
            sending_ms: 0.0,
            waiting_ms,
            receiving_ms,
            duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
            error: None,
        },
        false,
    )
}

fn build_http3_request(
    method: &Method,
    full_uri: &Uri,
    headers: &[(String, String)],
) -> Option<Request<()>> {
    let mut req_builder = Request::builder()
        .version(http::Version::HTTP_3)
        .method(method.clone())
        .uri(full_uri.clone())
        .header(
            http::header::USER_AGENT,
            concat!("LoadCompass/", env!("CARGO_PKG_VERSION")),
        );
    for (k, v) in headers {
        // RFC 9114 forbids connection-specific headers on HTTP/3 requests.
        if k.eq_ignore_ascii_case("connection")
            || k.eq_ignore_ascii_case("keep-alive")
            || k.eq_ignore_ascii_case("transfer-encoding")
            || k.eq_ignore_ascii_case("upgrade")
            || k.eq_ignore_ascii_case("host")
        {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            req_builder = req_builder.header(hn, hv);
        }
    }
    req_builder.body(()).ok()
}

async fn execute_http3(
    sender: &mut H3Sender,
    request: Request<()>,
    payload: Bytes,
    t_start: Instant,
    connecting_ms: f64,
    tls_ms: f64,
) -> (HttpResponse, bool) {
    let t_wait0 = Instant::now();
    let mut stream = match sender.send_request(request).await {
        Ok(s) => s,
        Err(e) => {
            return (
                HttpResponse {
                    status: None,
                    grpc_status: None,
                    grpc_message: None,
                    body: Vec::new(),
                    blocked_ms: 0.0,
                    connecting_ms,
                    tls_ms,
                    sending_ms: 0.0,
                    waiting_ms: t_wait0.elapsed().as_secs_f64() * 1000.0,
                    receiving_ms: 0.0,
                    duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    error: Some(format!("http3:{e}")),
                },
                true,
            );
        }
    };
    if !payload.is_empty() {
        if let Err(e) = stream.send_data(payload).await {
            return (
                HttpResponse {
                    status: None,
                    grpc_status: None,
                    grpc_message: None,
                    body: Vec::new(),
                    blocked_ms: 0.0,
                    connecting_ms,
                    tls_ms,
                    sending_ms: 0.0,
                    waiting_ms: t_wait0.elapsed().as_secs_f64() * 1000.0,
                    receiving_ms: 0.0,
                    duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    error: Some(format!("http3_send:{e}")),
                },
                true,
            );
        }
    }
    if let Err(e) = stream.finish().await {
        return (
            HttpResponse {
                status: None,
                grpc_status: None,
                grpc_message: None,
                body: Vec::new(),
                blocked_ms: 0.0,
                connecting_ms,
                tls_ms,
                sending_ms: 0.0,
                waiting_ms: t_wait0.elapsed().as_secs_f64() * 1000.0,
                receiving_ms: 0.0,
                duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                error: Some(format!("http3_finish:{e}")),
            },
            true,
        );
    }
    let resp = match stream.recv_response().await {
        Ok(r) => r,
        Err(e) => {
            return (
                HttpResponse {
                    status: None,
                    grpc_status: None,
                    grpc_message: None,
                    body: Vec::new(),
                    blocked_ms: 0.0,
                    connecting_ms,
                    tls_ms,
                    sending_ms: 0.0,
                    waiting_ms: t_wait0.elapsed().as_secs_f64() * 1000.0,
                    receiving_ms: 0.0,
                    duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                    error: Some(format!("http3_resp:{e}")),
                },
                true,
            );
        }
    };
    let waiting_ms = t_wait0.elapsed().as_secs_f64() * 1000.0;
    let status = resp.status().as_u16();
    let t_recv0 = Instant::now();
    let mut body = Vec::new();
    loop {
        match stream.recv_data().await {
            Ok(Some(mut chunk)) => {
                while chunk.has_remaining() {
                    let bytes = chunk.chunk();
                    body.extend_from_slice(bytes);
                    let len = bytes.len();
                    chunk.advance(len);
                }
            }
            Ok(None) => break,
            Err(e) => {
                return (
                    HttpResponse {
                        status: Some(status),
                        grpc_status: None,
                        grpc_message: None,
                        body: Vec::new(),
                        blocked_ms: 0.0,
                        connecting_ms,
                        tls_ms,
                        sending_ms: 0.0,
                        waiting_ms,
                        receiving_ms: t_recv0.elapsed().as_secs_f64() * 1000.0,
                        duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                        error: Some(format!("http3_body:{e}")),
                    },
                    false,
                );
            }
        }
    }
    let receiving_ms = t_recv0.elapsed().as_secs_f64() * 1000.0;
    (
        HttpResponse {
            status: Some(status),
            grpc_status: None,
            grpc_message: None,
            body,
            blocked_ms: 0.0,
            connecting_ms,
            tls_ms,
            sending_ms: 0.0,
            waiting_ms,
            receiving_ms,
            duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
            error: None,
        },
        false,
    )
}

#[allow(clippy::too_many_arguments)]
async fn send_timed_http3_inner(
    method_str: &str,
    full_url: &str,
    headers: &[(String, String)],
    body_bytes: Option<Vec<u8>>,
    t_start: Instant,
    pool: Option<&HttpConnPool>,
    tls: &TlsContext,
) -> HttpResponse {
    let err_resp = |msg: String, conn: f64, tls_ms: f64| HttpResponse {
        status: None,
        grpc_status: None,
        grpc_message: None,
        body: Vec::new(),
        blocked_ms: 0.0,
        connecting_ms: conn,
        tls_ms,
        sending_ms: 0.0,
        waiting_ms: 0.0,
        receiving_ms: 0.0,
        duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
        error: Some(msg),
    };

    let Ok(parsed) = Url::parse(full_url) else {
        return err_resp("invalid_url".into(), 0.0, 0.0);
    };
    if parsed.scheme() != "https" {
        return err_resp("http3_requires_https".into(), 0.0, 0.0);
    }
    let Some(host_raw) = parsed.host_str() else {
        return err_resp("missing_host".into(), 0.0, 0.0);
    };
    let host_clean = host_raw.trim_matches(|c| c == '[' || c == ']').to_string();
    let port = parsed.port_or_known_default().unwrap_or(443);
    let Ok(full_uri) = full_url.parse::<Uri>() else {
        return err_resp("invalid_uri".into(), 0.0, 0.0);
    };
    let Ok(method) = Method::from_bytes(method_str.as_bytes()) else {
        return err_resp("invalid_method".into(), 0.0, 0.0);
    };

    let payload = body_bytes.map(Bytes::from).unwrap_or_default();
    let pool_key = PoolKey {
        is_https: true,
        host: host_clean.clone(),
        port,
    };

    // 0. Reuse an active multiplexed QUIC / HTTP/3 connection if pooled
    if let Some(p) = pool {
        if let Some(mut sender) = p.get_h3(&pool_key) {
            let Some(request) = build_http3_request(&method, &full_uri, headers) else {
                return err_resp("request_build_failed".into(), 0.0, 0.0);
            };
            let (resp, stale_closed) =
                execute_http3(&mut sender, request, payload.clone(), t_start, 0.0, 0.0).await;
            if !stale_closed {
                return resp;
            }
            p.drop_h3(&pool_key);
            if !is_idempotent_read(&method) {
                return resp;
            }
        }
    }

    // 1. Resolve target socket address
    let t_conn0 = Instant::now();
    let target_addr = match tokio::net::lookup_host((host_clean.as_str(), port)).await {
        Ok(mut addrs) => match addrs.next() {
            Some(a) => a,
            None => {
                return err_resp(
                    "dns:no_addresses".into(),
                    t_conn0.elapsed().as_secs_f64() * 1000.0,
                    0.0,
                )
            }
        },
        Err(e) => {
            return err_resp(
                format!("dns:{e}"),
                t_conn0.elapsed().as_secs_f64() * 1000.0,
                0.0,
            )
        }
    };
    let connecting_ms = t_conn0.elapsed().as_secs_f64() * 1000.0;

    // 2. Dial QUIC + TLS 1.3 handshake (ALPN h3)
    let t_tls0 = Instant::now();
    let endpoint = if let Some(p) = pool {
        match p.get_or_init_h3_endpoint(target_addr.is_ipv6()) {
            Ok(ep) => ep,
            Err(e) => return err_resp(e, connecting_ms, 0.0),
        }
    } else {
        let bind_addr = if target_addr.is_ipv6() {
            SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
        } else {
            SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
        };
        let mut ep = match quinn::Endpoint::client(bind_addr) {
            Ok(ep) => ep,
            Err(e) => return err_resp(format!("quic_bind:{e}"), connecting_ms, 0.0),
        };
        ep.set_default_client_config(tls.h3_client_config());
        ep
    };

    let connecting = match endpoint.connect(target_addr, &host_clean) {
        Ok(c) => c,
        Err(e) => {
            return err_resp(
                format!("quic_connect:{e}"),
                connecting_ms,
                t_tls0.elapsed().as_secs_f64() * 1000.0,
            )
        }
    };
    let quic_conn = match connecting.await {
        Ok(c) => c,
        Err(e) => {
            return err_resp(
                format!("quic_tls:{e}"),
                connecting_ms,
                t_tls0.elapsed().as_secs_f64() * 1000.0,
            )
        }
    };
    let tls_ms = t_tls0.elapsed().as_secs_f64() * 1000.0;

    let (mut driver, mut sender) = match h3::client::new(h3_quinn::Connection::new(quic_conn)).await
    {
        Ok(pair) => pair,
        Err(e) => return err_resp(format!("http3_handshake:{e}"), connecting_ms, tls_ms),
    };
    tokio::spawn(async move {
        let _ = std::future::poll_fn(|cx| driver.poll_close(cx)).await;
    });

    if let Some(p) = pool {
        p.put_h3(pool_key, sender.clone());
    }
    let Some(request) = build_http3_request(&method, &full_uri, headers) else {
        return err_resp("request_build_failed".into(), connecting_ms, tls_ms);
    };
    let (resp, _) = execute_http3(
        &mut sender,
        request,
        payload,
        t_start,
        connecting_ms,
        tls_ms,
    )
    .await;
    resp
}

#[allow(clippy::too_many_arguments)]
async fn send_timed_sse_with_tls(
    method_str: &str,
    full_url: &str,
    headers: &[(String, String)],
    body_bytes: Option<Vec<u8>>,
    max_events: Option<u64>,
    done_marker: &str,
    timeout: Duration,
    tls: &TlsContext,
) -> (HttpResponse, SseStreamStats) {
    let t_start = Instant::now();
    let res = tokio::time::timeout(
        timeout,
        send_timed_sse_inner(
            method_str,
            full_url,
            headers,
            body_bytes,
            max_events,
            done_marker,
            t_start,
            tls,
        ),
    )
    .await;
    match res {
        Ok(pair) => pair,
        Err(_) => (
            HttpResponse {
                status: None,
                grpc_status: None,
                grpc_message: None,
                body: Vec::new(),
                blocked_ms: 0.0,
                connecting_ms: 0.0,
                tls_ms: 0.0,
                sending_ms: 0.0,
                waiting_ms: 0.0,
                receiving_ms: 0.0,
                duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                error: Some("timeout".into()),
            },
            SseStreamStats::default(),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
async fn send_timed_sse_inner(
    method_str: &str,
    full_url: &str,
    headers: &[(String, String)],
    body_bytes: Option<Vec<u8>>,
    max_events: Option<u64>,
    done_marker: &str,
    t_start: Instant,
    tls: &TlsContext,
) -> (HttpResponse, SseStreamStats) {
    let err_pair = |msg: String, conn: f64, tls_ms: f64| {
        (
            HttpResponse {
                status: None,
                grpc_status: None,
                grpc_message: None,
                body: Vec::new(),
                blocked_ms: 0.0,
                connecting_ms: conn,
                tls_ms,
                sending_ms: 0.0,
                waiting_ms: 0.0,
                receiving_ms: 0.0,
                duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                error: Some(msg),
            },
            SseStreamStats::default(),
        )
    };

    let Ok(parsed) = Url::parse(full_url) else {
        return err_pair("invalid_url".into(), 0.0, 0.0);
    };
    let is_https = match parsed.scheme() {
        "http" => false,
        "https" => true,
        _ => return err_pair("unsupported_scheme".into(), 0.0, 0.0),
    };
    let Some(host_raw) = parsed.host_str() else {
        return err_pair("missing_host".into(), 0.0, 0.0);
    };
    let host_clean = host_raw.trim_matches(|c| c == '[' || c == ']');
    let port = parsed
        .port_or_known_default()
        .unwrap_or(if is_https { 443 } else { 80 });
    let host_header = match parsed.port() {
        Some(p) => format!("{host_raw}:{p}"),
        None => host_raw.to_string(),
    };
    let path_and_q = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_string(),
    };
    let Ok(uri) = path_and_q.parse::<Uri>() else {
        return err_pair("invalid_uri".into(), 0.0, 0.0);
    };
    let Ok(method) = Method::from_bytes(method_str.as_bytes()) else {
        return err_pair("invalid_method".into(), 0.0, 0.0);
    };

    let mut req_headers = headers.to_vec();
    if !req_headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("accept"))
    {
        req_headers.push(("accept".into(), "text/event-stream".into()));
    }
    let payload = body_bytes.map(Bytes::from).unwrap_or_default();
    let Some(req) = build_http1_request(&method, &uri, &host_header, &req_headers, payload, false)
    else {
        return err_pair("request_build_failed".into(), 0.0, 0.0);
    };

    let t_conn0 = Instant::now();
    let tcp = match TcpStream::connect((host_clean, port)).await {
        Ok(s) => s,
        Err(e) => {
            return err_pair(
                format!("connect:{e}"),
                t_conn0.elapsed().as_secs_f64() * 1000.0,
                0.0,
            )
        }
    };
    let _ = tcp.set_nodelay(true);
    let connecting_ms = t_conn0.elapsed().as_secs_f64() * 1000.0;

    let mut tls_ms = 0.0;
    let t_send0 = Instant::now();
    let resp_res = if is_https {
        let t_tls0 = Instant::now();
        let server_name = match parse_server_name(host_clean) {
            Ok(sn) => sn,
            Err(e) => return err_pair(format!("tls:{e}"), connecting_ms, 0.0),
        };
        let tls_stream = match tls.h1_connector().connect(server_name, tcp).await {
            Ok(s) => s,
            Err(e) => {
                return err_pair(
                    format!("tls:{e}"),
                    connecting_ms,
                    t_tls0.elapsed().as_secs_f64() * 1000.0,
                )
            }
        };
        tls_ms = t_tls0.elapsed().as_secs_f64() * 1000.0;
        let io = TokioIo::new(tls_stream);
        let (mut sender, conn) = match hyper::client::conn::http1::handshake(io).await {
            Ok(pair) => pair,
            Err(e) => return err_pair(format!("http1_handshake:{e}"), connecting_ms, tls_ms),
        };
        tokio::spawn(async move {
            let _ = conn.await;
        });
        sender.send_request(req).await
    } else {
        let io = TokioIo::new(tcp);
        let (mut sender, conn) = match hyper::client::conn::http1::handshake(io).await {
            Ok(pair) => pair,
            Err(e) => return err_pair(format!("http1_handshake:{e}"), connecting_ms, 0.0),
        };
        tokio::spawn(async move {
            let _ = conn.await;
        });
        sender.send_request(req).await
    };

    let response = match resp_res {
        Ok(r) => r,
        Err(e) => return err_pair(format!("sse_send:{e}"), connecting_ms, tls_ms),
    };
    let status = response.status().as_u16();
    let t_hdr_ms = t_send0.elapsed().as_secs_f64() * 1000.0;

    let mut body_stream = response.into_body();
    let mut line_buf: Vec<u8> = Vec::new();
    let mut collected_body: Vec<u8> = Vec::new();
    const MAX_SSE_BODY_BYTES: usize = 256 * 1024;
    let mut stats = SseStreamStats::default();
    let mut stream_err: Option<String> = None;

    let process_line = |line: &str,
                        stats: &mut SseStreamStats,
                        collected: &mut Vec<u8>,
                        t_send0: Instant|
     -> bool {
        if let Some(rest) = line.strip_prefix("data:") {
            let payload_txt = rest.strip_prefix(' ').unwrap_or(rest);
            if !done_marker.is_empty() && payload_txt.trim() == done_marker {
                stats.completed = true;
                return true;
            }
            if !payload_txt.is_empty() {
                if stats.ttft_ms.is_none() {
                    stats.ttft_ms = Some(t_send0.elapsed().as_secs_f64() * 1000.0);
                }
                stats.events += 1;
                if collected.len() < MAX_SSE_BODY_BYTES {
                    if !collected.is_empty() {
                        collected.push(b'\n');
                    }
                    let remain = MAX_SSE_BODY_BYTES - collected.len();
                    let bytes = payload_txt.as_bytes();
                    collected.extend_from_slice(&bytes[..bytes.len().min(remain)]);
                }
                if let Some(cap) = max_events {
                    if stats.events >= cap {
                        stats.completed = true;
                        return true;
                    }
                }
            }
        }
        false
    };

    let mut stopped_early = false;
    while let Some(frame_res) = body_stream.frame().await {
        match frame_res {
            Ok(frame) => {
                if let Some(chunk) = frame.data_ref() {
                    line_buf.extend_from_slice(chunk);
                    while let Some(nl_pos) = line_buf.iter().position(|&b| b == b'\n') {
                        let raw_line: Vec<u8> = line_buf.drain(..=nl_pos).collect();
                        let line_str = String::from_utf8_lossy(&raw_line);
                        let trimmed = line_str.trim_end_matches(&['\r', '\n'][..]);
                        if process_line(trimmed, &mut stats, &mut collected_body, t_send0) {
                            stopped_early = true;
                            break;
                        }
                    }
                    if stopped_early {
                        break;
                    }
                }
            }
            Err(e) => {
                stream_err = Some(format!("sse_stream:{e}"));
                break;
            }
        }
    }
    if !stopped_early && stream_err.is_none() {
        if !line_buf.is_empty() {
            let line_str = String::from_utf8_lossy(&line_buf);
            let trimmed = line_str.trim_end_matches(&['\r', '\n'][..]);
            let _ = process_line(trimmed, &mut stats, &mut collected_body, t_send0);
        }
        if status < 400 {
            stats.completed = true;
        }
    }

    let total_ms = t_start.elapsed().as_secs_f64() * 1000.0;
    let waiting_ms = stats.ttft_ms.unwrap_or(t_hdr_ms);
    let receiving_ms = (total_ms - connecting_ms - tls_ms - waiting_ms).max(0.0);
    (
        HttpResponse {
            status: Some(status),
            grpc_status: None,
            grpc_message: None,
            body: collected_body,
            blocked_ms: 0.0,
            connecting_ms,
            tls_ms,
            sending_ms: 0.0,
            waiting_ms,
            receiving_ms,
            duration_ms: total_ms,
            error: stream_err,
        },
        stats,
    )
}

#[allow(clippy::too_many_arguments)]
async fn send_timed_ws_with_tls(
    full_url: &str,
    headers: &[(String, String)],
    payload_text: String,
    rounds: u64,
    timeout: Duration,
    tls: &TlsContext,
) -> (HttpResponse, WsExchangeStats) {
    let t_start = Instant::now();
    let res = tokio::time::timeout(
        timeout,
        send_timed_ws_inner(full_url, headers, payload_text, rounds, t_start, tls),
    )
    .await;
    match res {
        Ok(pair) => pair,
        Err(_) => (
            HttpResponse {
                status: None,
                grpc_status: None,
                grpc_message: None,
                body: Vec::new(),
                blocked_ms: 0.0,
                connecting_ms: 0.0,
                tls_ms: 0.0,
                sending_ms: 0.0,
                waiting_ms: 0.0,
                receiving_ms: 0.0,
                duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                error: Some("timeout".into()),
            },
            WsExchangeStats::default(),
        ),
    }
}

async fn run_ws_exchange_loop<S>(
    ws: &mut tokio_tungstenite::WebSocketStream<S>,
    payload_text: &str,
    rounds: u64,
) -> (Vec<u8>, WsExchangeStats, Option<String>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let mut stats = WsExchangeStats::default();
    let mut last_reply: Vec<u8> = Vec::new();
    let mut rtt_sum = 0.0_f64;
    let mut rtt_count = 0_u64;

    for _ in 0..rounds.max(1) {
        let t_msg0 = Instant::now();
        if let Err(e) = ws
            .send(Message::Text(payload_text.to_string().into()))
            .await
        {
            return (last_reply, stats, Some(format!("ws_send:{e}")));
        }
        stats.messages_sent += 1;

        let mut got_reply = false;
        while let Some(msg_res) = ws.next().await {
            match msg_res {
                Ok(Message::Text(txt)) => {
                    rtt_sum += t_msg0.elapsed().as_secs_f64() * 1000.0;
                    rtt_count += 1;
                    stats.messages_received += 1;
                    last_reply = txt.as_bytes().to_vec();
                    got_reply = true;
                    break;
                }
                Ok(Message::Binary(bin)) => {
                    rtt_sum += t_msg0.elapsed().as_secs_f64() * 1000.0;
                    rtt_count += 1;
                    stats.messages_received += 1;
                    last_reply = bin.to_vec();
                    got_reply = true;
                    break;
                }
                Ok(Message::Ping(p)) => {
                    let _ = ws.send(Message::Pong(p)).await;
                }
                Ok(Message::Pong(_)) | Ok(Message::Frame(_)) => {}
                Ok(Message::Close(_)) => {
                    return (last_reply, stats, Some("ws_closed_before_reply".into()));
                }
                Err(e) => {
                    return (last_reply, stats, Some(format!("ws_recv:{e}")));
                }
            }
        }
        if !got_reply {
            return (last_reply, stats, Some("ws_eof_before_reply".into()));
        }
    }

    let _ = ws.close(None).await;
    if rtt_count > 0 {
        stats.rtt_ms = Some(rtt_sum / rtt_count as f64);
    }
    stats.completed = true;
    (last_reply, stats, None)
}

async fn send_timed_ws_inner(
    full_url: &str,
    headers: &[(String, String)],
    payload_text: String,
    rounds: u64,
    t_start: Instant,
    tls: &TlsContext,
) -> (HttpResponse, WsExchangeStats) {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::Error as WsError;

    let err_pair = |msg: String, status: Option<u16>, conn: f64, tls_ms: f64| {
        (
            HttpResponse {
                status,
                grpc_status: None,
                grpc_message: None,
                body: Vec::new(),
                blocked_ms: 0.0,
                connecting_ms: conn,
                tls_ms,
                sending_ms: 0.0,
                waiting_ms: 0.0,
                receiving_ms: 0.0,
                duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                error: Some(msg),
            },
            WsExchangeStats::default(),
        )
    };

    let Ok(mut parsed) = Url::parse(full_url) else {
        return err_pair("invalid_url".into(), None, 0.0, 0.0);
    };
    let is_tls = match parsed.scheme() {
        "ws" => false,
        "wss" => true,
        "http" => {
            let _ = parsed.set_scheme("ws");
            false
        }
        "https" => {
            let _ = parsed.set_scheme("wss");
            true
        }
        _ => return err_pair("unsupported_scheme".into(), None, 0.0, 0.0),
    };
    let Some(host_raw) = parsed.host_str() else {
        return err_pair("missing_host".into(), None, 0.0, 0.0);
    };
    let host_clean = host_raw.trim_matches(|c| c == '[' || c == ']').to_string();
    let port = parsed
        .port_or_known_default()
        .unwrap_or(if is_tls { 443 } else { 80 });

    let Ok(mut request) = parsed.as_str().into_client_request() else {
        return err_pair("ws_request_build_failed".into(), None, 0.0, 0.0);
    };
    for (k, v) in headers {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            request.headers_mut().insert(name, val);
        }
    }

    let t_conn0 = Instant::now();
    let tcp = match TcpStream::connect((host_clean.as_str(), port)).await {
        Ok(s) => s,
        Err(e) => {
            return err_pair(
                format!("connect:{e}"),
                None,
                t_conn0.elapsed().as_secs_f64() * 1000.0,
                0.0,
            )
        }
    };
    let _ = tcp.set_nodelay(true);
    let connecting_ms = t_conn0.elapsed().as_secs_f64() * 1000.0;

    if is_tls {
        let t_tls0 = Instant::now();
        let server_name = match parse_server_name(&host_clean) {
            Ok(sn) => sn,
            Err(e) => return err_pair(format!("tls:{e}"), None, connecting_ms, 0.0),
        };
        let tls_stream = match tls.h1_connector().connect(server_name, tcp).await {
            Ok(s) => s,
            Err(e) => {
                return err_pair(
                    format!("tls:{e}"),
                    None,
                    connecting_ms,
                    t_tls0.elapsed().as_secs_f64() * 1000.0,
                )
            }
        };
        let tls_ms = t_tls0.elapsed().as_secs_f64() * 1000.0;
        let (mut ws, hs_resp) = match tokio_tungstenite::client_async(request, tls_stream).await {
            Ok(pair) => pair,
            Err(WsError::Http(r)) => {
                let code = r.status().as_u16();
                return err_pair(
                    format!("ws_handshake_http_{code}"),
                    Some(code),
                    connecting_ms,
                    tls_ms,
                );
            }
            Err(e) => {
                return err_pair(format!("ws_handshake:{e}"), None, connecting_ms, tls_ms);
            }
        };
        let status = hs_resp.status().as_u16();
        let (body, stats, err) = run_ws_exchange_loop(&mut ws, &payload_text, rounds).await;
        let total_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        let waiting_ms = stats.rtt_ms.unwrap_or(0.0);
        let receiving_ms = (total_ms - connecting_ms - tls_ms - waiting_ms).max(0.0);
        (
            HttpResponse {
                status: Some(status),
                grpc_status: None,
                grpc_message: None,
                body,
                blocked_ms: 0.0,
                connecting_ms,
                tls_ms,
                sending_ms: 0.0,
                waiting_ms,
                receiving_ms,
                duration_ms: total_ms,
                error: err,
            },
            stats,
        )
    } else {
        let (mut ws, hs_resp) = match tokio_tungstenite::client_async(request, tcp).await {
            Ok(pair) => pair,
            Err(WsError::Http(r)) => {
                let code = r.status().as_u16();
                return err_pair(
                    format!("ws_handshake_http_{code}"),
                    Some(code),
                    connecting_ms,
                    0.0,
                );
            }
            Err(e) => {
                return err_pair(format!("ws_handshake:{e}"), None, connecting_ms, 0.0);
            }
        };
        let status = hs_resp.status().as_u16();
        let (body, stats, err) = run_ws_exchange_loop(&mut ws, &payload_text, rounds).await;
        let total_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        let waiting_ms = stats.rtt_ms.unwrap_or(0.0);
        let receiving_ms = (total_ms - connecting_ms - waiting_ms).max(0.0);
        (
            HttpResponse {
                status: Some(status),
                grpc_status: None,
                grpc_message: None,
                body,
                blocked_ms: 0.0,
                connecting_ms,
                tls_ms: 0.0,
                sending_ms: 0.0,
                waiting_ms,
                receiving_ms,
                duration_ms: total_ms,
                error: err,
            },
            stats,
        )
    }
}

fn fill_template(
    val: &Value,
    run_id: &str,
    iter: u64,
    vu: usize,
    trace_id: &str,
    extracted: &HashMap<String, String>,
) -> Value {
    match val {
        Value::String(s) => {
            Value::String(fill_template_str(s, run_id, iter, vu, trace_id, extracted))
        }
        Value::Array(arr) => Value::Array(
            arr.iter()
                .map(|x| fill_template(x, run_id, iter, vu, trace_id, extracted))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(
                    k.clone(),
                    fill_template(v, run_id, iter, vu, trace_id, extracted),
                );
            }
            Value::Object(out)
        }
        _ => val.clone(),
    }
}

fn fill_template_str(
    s: &str,
    run_id: &str,
    iter: u64,
    vu: usize,
    trace_id: &str,
    extracted: &HashMap<String, String>,
) -> String {
    static PH_RE: OnceLock<Regex> = OnceLock::new();
    let re = PH_RE.get_or_init(|| Regex::new(r"\{\{([^{}]+)\}\}").unwrap());
    re.replace_all(s, |caps: &regex::Captures| {
        let tok = caps[1].trim();
        match tok {
            "run_id" => run_id.to_string(),
            "iter" => iter.to_string(),
            "vu" => vu.to_string(),
            "trace_id" => trace_id.to_string(),
            _ if tok.starts_with("extracted.") => {
                let key = &tok["extracted.".len()..];
                extracted.get(key).cloned().unwrap_or_default()
            }
            _ if tok.starts_with("pool.") => extracted.get(tok).cloned().unwrap_or_default(),
            _ => String::new(),
        }
    })
    .into_owned()
}

fn build_url_with_query(base: &str, path: &str, query: Option<&Map<String, Value>>) -> String {
    let mut url = format!("{base}{path}");
    if let Some(q) = query {
        if !q.is_empty() {
            let mut ser = form_urlencoded::Serializer::new(String::new());
            for (k, v) in q {
                let s = match v {
                    Value::String(st) => st.clone(),
                    Value::Null => "null".into(),
                    other => other.to_string(),
                };
                ser.append_pair(k, &s);
            }
            url.push('?');
            url.push_str(&ser.finish());
        }
    }
    url
}

fn resolve_runtime_headers(execution: &Value, step: Option<&Value>) -> Vec<(String, String)> {
    let mut merged: BTreeMap<String, (String, String)> = BTreeMap::new();
    if let Some(h) = execution
        .get("headers_from_env")
        .and_then(|v| v.as_object())
    {
        for (k, v) in h {
            if let Some(env_key) = v.as_str() {
                if let Ok(val) = std::env::var(env_key) {
                    if !val.is_empty() {
                        merged.insert(k.to_lowercase(), (k.clone(), val));
                    }
                }
            }
        }
    }
    if let Some(st) = step {
        if let Some(h) = st.get("headers_from_env").and_then(|v| v.as_object()) {
            for (k, v) in h {
                if let Some(env_key) = v.as_str() {
                    if let Ok(val) = std::env::var(env_key) {
                        if !val.is_empty() {
                            merged.insert(k.to_lowercase(), (k.clone(), val));
                        }
                    }
                }
            }
        }
    }
    merged.into_values().collect()
}

fn check_assertions_with_sse(
    resp: &HttpResponse,
    assertions: &[Value],
    sse: Option<&SseStreamStats>,
) -> bool {
    let Some(status) = resp.status else {
        return false;
    };
    let parsed_json: Option<Value> = serde_json::from_slice(&resp.body).ok();
    for a in assertions {
        let kind = a["kind"].as_str().unwrap_or("");
        if kind == "status" {
            if a["equals"].as_i64() != Some(status as i64) {
                return false;
            }
            continue;
        }
        if kind == "grpc_status" {
            let want = a["equals"].as_i64().map(|v| v as i32);
            if resp.grpc_status != want {
                return false;
            }
            continue;
        }
        if kind == "sse_events_min" {
            let want = a["equals"].as_u64().unwrap_or(0);
            let got = sse.map(|s| s.events).unwrap_or(0);
            if got < want {
                return false;
            }
            continue;
        }
        if kind == "body_non_empty" {
            let want = a["equals"].as_bool().unwrap_or(true);
            let non_empty = !resp.body.is_empty();
            if non_empty != want {
                return false;
            }
            continue;
        }
        if kind == "body_contains" {
            let needle = a["equals"].as_str().unwrap_or("");
            let body_str = String::from_utf8_lossy(&resp.body);
            if !body_str.contains(needle) {
                return false;
            }
            continue;
        }
        let Some(ref doc) = parsed_json else {
            return false;
        };
        let path = a["path"].as_str().unwrap_or("");
        let Some(val) = extract_json_path(doc, path) else {
            return false;
        };
        if kind == "json_type" {
            let want = a["equals"].as_str().unwrap_or("");
            let matched = match want {
                "array" => val.is_array(),
                "object" => val.is_object(),
                "string" => val.is_string(),
                "number" => val.is_number(),
                "boolean" => val.is_boolean(),
                "null" => val.is_null(),
                _ => false,
            };
            if !matched {
                return false;
            }
        } else if kind == "json_value" && val != &a["equals"] {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// L2 / L3 Pre-flight probes, trace collection, cleanup & residue check
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn append_safe_headers(
    headers: &mut Vec<(String, String)>,
    obj: &Value,
    is_write_lvl: bool,
    run_id: &str,
    iter: u64,
    vu_id: usize,
    trace_id: &str,
    extracted: &HashMap<String, String>,
    skip_lower: Option<&str>,
) {
    let Some(map) = obj.get("headers").and_then(|v| v.as_object()) else {
        return;
    };
    for (k, v) in map {
        if let Some(skip) = skip_lower {
            if k.eq_ignore_ascii_case(skip) {
                continue;
            }
        }
        let Some(raw) = v.as_str() else {
            continue;
        };
        let rendered = if is_write_lvl {
            fill_template_str(raw, run_id, iter, vu_id, trace_id, extracted)
        } else {
            raw.to_string()
        };
        if let Some(existing) = headers
            .iter_mut()
            .find(|(ek, _)| ek.eq_ignore_ascii_case(k))
        {
            existing.1 = rendered;
        } else {
            headers.push((k.clone(), rendered));
        }
    }
}

pub async fn run_misrouting_probe(execution: &Value) -> Value {
    run_misrouting_probe_with_tls(execution, &TlsContext::default_shared()).await
}

pub async fn run_misrouting_probe_with_tls(execution: &Value, tls: &TlsContext) -> Value {
    let iso = &execution["isolation"];
    let probe = &iso["misrouting_probe"];
    let marker_low = iso["marker_header"]
        .as_str()
        .unwrap_or("X-LoadCompass-Run")
        .to_lowercase();
    let empty_ext = HashMap::new();
    let probe_run = "misrouting-probe";
    let mut headers: Vec<(String, String)> = resolve_runtime_headers(execution, None)
        .into_iter()
        .filter(|(k, _)| k.to_lowercase() != marker_low)
        .collect();
    append_safe_headers(
        &mut headers,
        probe,
        true,
        probe_run,
        0,
        0,
        "",
        &empty_ext,
        Some(&marker_low),
    );
    let body = probe.get("body").map(|b| {
        headers.push(("Content-Type".into(), "application/json".into()));
        let filled = fill_template(b, probe_run, 0, 0, "", &empty_ext);
        serde_json::to_vec(&filled).unwrap_or_default()
    });
    let url = build_url_with_query(
        execution["base_url"].as_str().unwrap_or(""),
        probe["path"].as_str().unwrap_or(""),
        probe.get("query").and_then(|v| v.as_object()),
    );
    let resp = send_timed_http_protocol_with_tls(
        "http1",
        probe["method"].as_str().unwrap_or("POST"),
        &url,
        &headers,
        body,
        Duration::from_secs(10),
        None,
        tls,
    )
    .await;
    let expected: Vec<i64> = probe["expect_status"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_i64()).collect())
        .unwrap_or_default();
    let passed = resp.error.is_none()
        && resp
            .status
            .map(|s| expected.contains(&(s as i64)))
            .unwrap_or(false);
    json!({
        "attempted": true,
        "passed": passed,
        "status": resp.status,
        "expected_statuses": expected,
        "checked_at": Utc::now().to_rfc3339(),
        "error": resp.error,
    })
}

pub async fn run_late_callback_probe(execution: &Value) -> Value {
    run_late_callback_probe_with_tls(execution, &TlsContext::default_shared()).await
}

pub async fn run_late_callback_probe_with_tls(execution: &Value, tls: &TlsContext) -> Value {
    let Some(probe) = execution
        .get("chain")
        .and_then(|c| c.get("late_callback_probe"))
        .filter(|v| v.is_object())
    else {
        return json!({
            "attempted": false,
            "passed": Value::Null,
            "status": Value::Null,
            "expected_statuses": [],
            "checked_at": Utc::now().to_rfc3339(),
            "error": Value::Null,
        });
    };
    let marker_low = execution["isolation"]["marker_header"]
        .as_str()
        .unwrap_or("X-LoadCompass-Run")
        .to_lowercase();
    let corr_low = execution["chain"]["correlation_header"]
        .as_str()
        .unwrap_or("X-LoadCompass-Trace")
        .to_lowercase();
    let mut headers: Vec<(String, String)> = resolve_runtime_headers(execution, None)
        .into_iter()
        .filter(|(k, _)| {
            let l = k.to_lowercase();
            l != marker_low && l != corr_low
        })
        .collect();
    let body = probe.get("body").map(|b| {
        headers.push(("Content-Type".into(), "application/json".into()));
        serde_json::to_vec(b).unwrap_or_default()
    });
    let url = build_url_with_query(
        execution["base_url"].as_str().unwrap_or(""),
        probe["path"].as_str().unwrap_or(""),
        probe.get("query").and_then(|v| v.as_object()),
    );
    let resp = send_timed_http_protocol_with_tls(
        "http1",
        probe["method"].as_str().unwrap_or("POST"),
        &url,
        &headers,
        body,
        Duration::from_secs(10),
        None,
        tls,
    )
    .await;
    let expected: Vec<i64> = probe["expect_status"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_i64()).collect())
        .unwrap_or_default();
    let passed = resp.error.is_none()
        && resp
            .status
            .map(|s| expected.contains(&(s as i64)))
            .unwrap_or(false);
    json!({
        "attempted": true,
        "passed": passed,
        "status": resp.status,
        "expected_statuses": expected,
        "checked_at": Utc::now().to_rfc3339(),
        "error": resp.error,
    })
}

pub async fn run_cleanup(execution: &Value, run_id: &str) -> Value {
    run_cleanup_with_tls(execution, run_id, &TlsContext::default_shared()).await
}

pub async fn run_cleanup_with_tls(execution: &Value, run_id: &str, tls: &TlsContext) -> Value {
    let iso = &execution["isolation"];
    let cln = &iso["cleanup"];
    let empty_ext = HashMap::new();
    let mut headers = resolve_runtime_headers(execution, None);
    append_safe_headers(&mut headers, cln, true, run_id, 0, 0, "", &empty_ext, None);
    headers.push((
        iso["marker_header"]
            .as_str()
            .unwrap_or("X-LoadCompass-Run")
            .to_string(),
        run_id.to_string(),
    ));
    let path = fill_template_str(
        cln["path"].as_str().unwrap_or(""),
        run_id,
        0,
        0,
        "",
        &empty_ext,
    );
    let body = cln.get("body").map(|b| {
        headers.push(("Content-Type".into(), "application/json".into()));
        let filled = fill_template(b, run_id, 0, 0, "", &empty_ext);
        serde_json::to_vec(&filled).unwrap_or_default()
    });
    let url = build_url_with_query(
        execution["base_url"].as_str().unwrap_or(""),
        &path,
        cln.get("query").and_then(|v| v.as_object()),
    );
    let t0 = Instant::now();
    let resp = send_timed_http_protocol_with_tls(
        "http1",
        cln["method"].as_str().unwrap_or("DELETE"),
        &url,
        &headers,
        body,
        Duration::from_secs(15),
        None,
        tls,
    )
    .await;
    let duration = (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0;
    let expected: Vec<i64> = cln["expect_status"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_i64()).collect())
        .unwrap_or_default();
    let passed = resp.error.is_none()
        && resp
            .status
            .map(|s| expected.contains(&(s as i64)))
            .unwrap_or(false);
    json!({
        "attempted": true,
        "passed": passed,
        "status": resp.status,
        "expected_statuses": expected,
        "duration_seconds": duration,
        "error": resp.error,
    })
}

pub async fn run_residue_check(execution: &Value, run_id: &str) -> Value {
    run_residue_check_with_tls(execution, run_id, &TlsContext::default_shared()).await
}

pub async fn run_residue_check_with_tls(
    execution: &Value,
    run_id: &str,
    tls: &TlsContext,
) -> Value {
    let iso = &execution["isolation"];
    let chk = &iso["residue_check"];
    let empty_ext = HashMap::new();
    let mut headers = resolve_runtime_headers(execution, None);
    append_safe_headers(&mut headers, chk, true, run_id, 0, 0, "", &empty_ext, None);
    headers.push((
        iso["marker_header"]
            .as_str()
            .unwrap_or("X-LoadCompass-Run")
            .to_string(),
        run_id.to_string(),
    ));
    let path = fill_template_str(
        chk["path"].as_str().unwrap_or(""),
        run_id,
        0,
        0,
        "",
        &empty_ext,
    );
    let url = build_url_with_query(
        execution["base_url"].as_str().unwrap_or(""),
        &path,
        chk.get("query").and_then(|v| v.as_object()),
    );
    let resp = send_timed_http_protocol_with_tls(
        "http1",
        chk["method"].as_str().unwrap_or("GET"),
        &url,
        &headers,
        None,
        Duration::from_secs(10),
        None,
        tls,
    )
    .await;
    let expected = chk["expect_status"].as_i64().unwrap_or(200);
    let mut remaining: Option<f64> = None;
    let mut parse_err = resp.error.clone();
    if parse_err.is_none() && resp.status == Some(expected as u16) {
        match serde_json::from_slice::<Value>(&resp.body) {
            Ok(doc) => {
                let zpath = chk["expect_zero_path"].as_str().unwrap_or("$.remaining");
                match extract_json_path(&doc, zpath) {
                    Some(v) if !v.is_boolean() => match v.as_f64() {
                        Some(n) if n.is_finite() => remaining = Some(n),
                        _ => parse_err = Some("invalid_residue_value".into()),
                    },
                    _ => parse_err = Some("invalid_residue_value".into()),
                }
            }
            Err(_) => parse_err = Some("invalid_residue_json".into()),
        }
    }
    let passed =
        parse_err.is_none() && resp.status == Some(expected as u16) && remaining == Some(0.0);
    json!({
        "attempted": true,
        "passed": passed,
        "status": resp.status,
        "expected_status": expected,
        "remaining": remaining.map(|r| if r.fract() == 0.0 { json!(r as i64) } else { json!(r) }).unwrap_or(Value::Null),
        "error": parse_err,
    })
}

pub async fn collect_chain_traces(execution: &Value, run_id: &str) -> Value {
    collect_chain_traces_with_tls(execution, run_id, &TlsContext::default_shared()).await
}

pub async fn collect_chain_traces_with_tls(
    execution: &Value,
    run_id: &str,
    tls: &TlsContext,
) -> Value {
    let iso = &execution["isolation"];
    let tq = &execution["chain"]["trace_query"];
    let empty_ext = HashMap::new();
    let mut headers = resolve_runtime_headers(execution, None);
    append_safe_headers(&mut headers, tq, true, run_id, 0, 0, "", &empty_ext, None);
    headers.push((
        iso["marker_header"]
            .as_str()
            .unwrap_or("X-LoadCompass-Run")
            .to_string(),
        run_id.to_string(),
    ));
    let path = fill_template_str(
        tq["path"].as_str().unwrap_or(""),
        run_id,
        0,
        0,
        "",
        &empty_ext,
    );
    let url = build_url_with_query(
        execution["base_url"].as_str().unwrap_or(""),
        &path,
        tq.get("query").and_then(|v| v.as_object()),
    );
    let resp = send_timed_http_protocol_with_tls(
        "http1",
        tq["method"].as_str().unwrap_or("GET"),
        &url,
        &headers,
        None,
        Duration::from_secs(15),
        None,
        tls,
    )
    .await;
    let expected = tq["expect_status"].as_i64().unwrap_or(200);
    let mut sanitized = Vec::new();
    let mut parse_err = resp.error.clone();
    if parse_err.is_none() && resp.status == Some(expected as u16) {
        match serde_json::from_slice::<Value>(&resp.body) {
            Ok(doc) => {
                let ip = tq["items_path"].as_str().unwrap_or("$.traces");
                match extract_json_path(&doc, ip).and_then(|v| v.as_array()) {
                    Some(items) => {
                        for entry in items.iter().take(5000) {
                            let Some(em) = entry.as_object() else {
                                continue;
                            };
                            let st: String = em
                                .get("status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("unknown")
                                .chars()
                                .take(32)
                                .collect();
                            let mut hops = Vec::new();
                            if let Some(raw_hops) = em.get("hops").and_then(|v| v.as_array()) {
                                for h in raw_hops.iter().take(64) {
                                    let Some(hm) = h.as_object() else { continue };
                                    let svc = hm
                                        .get("service")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .trim();
                                    if svc.is_empty() || svc.len() > 128 || svc.contains("://") {
                                        continue;
                                    }
                                    let raw_kind = hm
                                        .get("kind")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("http")
                                        .to_lowercase();
                                    let kind = match raw_kind.as_str() {
                                        "http" | "message" | "retry" | "callback" | "storage"
                                        | "worker" => raw_kind,
                                        _ => "http".into(),
                                    };
                                    let dur = hm
                                        .get("duration_ms")
                                        .and_then(|v| v.as_f64())
                                        .filter(|f| f.is_finite() && *f >= 0.0)
                                        .map(|f| (f * 1000.0).round() / 1000.0);
                                    let hst: String = hm
                                        .get("status")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("ok")
                                        .to_lowercase()
                                        .chars()
                                        .take(32)
                                        .collect();
                                    hops.push(json!({
                                        "service": svc,
                                        "kind": kind,
                                        "duration_ms": dur,
                                        "status": hst,
                                    }));
                                }
                            }
                            let total_ms = em
                                .get("total_ms")
                                .and_then(|v| v.as_f64())
                                .filter(|f| f.is_finite() && *f >= 0.0)
                                .map(|f| (f * 1000.0).round() / 1000.0);
                            let nonneg = |k: &str| {
                                em.get(k)
                                    .and_then(|v| v.as_i64())
                                    .filter(|n| *n >= 0)
                                    .unwrap_or(0)
                            };
                            sanitized.push(json!({
                                "status": st,
                                "total_ms": total_ms,
                                "retries": nonneg("retries"),
                                "duplicate_deliveries": nonneg("duplicate_deliveries"),
                                "late_callbacks_rejected": nonneg("late_callbacks_rejected"),
                                "marker_missing_rejected": nonneg("marker_missing_rejected"),
                                "consumer_restarts": nonneg("consumer_restarts"),
                                "hops": hops,
                            }));
                        }
                    }
                    None => parse_err = Some("invalid_traces_array".into()),
                }
            }
            Err(_) => parse_err = Some("invalid_traces_json".into()),
        }
    }
    let passed =
        parse_err.is_none() && resp.status == Some(expected as u16) && !sanitized.is_empty();
    json!({
        "attempted": true,
        "passed": passed,
        "status": resp.status,
        "expected_status": expected,
        "trace_count": sanitized.len(),
        "traces": sanitized,
        "error": parse_err,
    })
}

// ---------------------------------------------------------------------------
// Metrics aggregation & headroom sampling
// ---------------------------------------------------------------------------

fn latency_summary(samples: &[f64]) -> Value {
    if samples.is_empty() {
        return json!({"observed": 0, "p50": Value::Null, "p95": Value::Null, "p99": Value::Null, "max": Value::Null});
    }
    let mut ordered = samples.to_vec();
    ordered.sort_by(|a, b| a.total_cmp(b));
    let n = ordered.len();
    let pct = |p: f64| -> f64 {
        let idx = ((n as f64 * p).ceil() as usize)
            .saturating_sub(1)
            .min(n - 1);
        (ordered[idx] * 1000.0).round() / 1000.0
    };
    json!({
        "observed": n,
        "p50": pct(0.50),
        "p95": pct(0.95),
        "p99": pct(0.99),
        "max": (ordered[n - 1] * 1000.0).round() / 1000.0,
    })
}

#[derive(Default)]
struct Bucket {
    iterations: u64,
    dropped_iterations: u64,
    requests: u64,
    http_failed: u64,
    business_ok_requests: u64,
    business_failed_requests: u64,
    business_ok_iterations: u64,
    business_failed_iterations: u64,
    peak_vus: Option<usize>,
    latencies: Vec<f64>,
}

#[derive(Default)]
struct StepStats {
    requests: u64,
    http_failed: u64,
    business_ok_requests: u64,
    business_failed_requests: u64,
    latencies: Vec<f64>,
    ttfb_latencies: Vec<f64>,
}

#[derive(Clone)]
struct SlowTraceSample {
    trace_id: String,
    step: String,
    method: String,
    status: Option<u16>,
    business_ok: Option<bool>,
    duration_ms: f64,
    ttfb_ms: f64,
    ts: i64,
    completion_ms: Option<f64>,
    terminal_ok: Option<bool>,
    timed_out: Option<bool>,
}

#[derive(Clone)]
struct AsyncTaskSample {
    step: String,
    submit_ms: f64,
    finish_ms: f64,
    duration_ms: f64,
    ok: bool,
    timed_out: bool,
}

fn round_metric(val: f64, digits: i32) -> f64 {
    let scale = 10_f64.powi(digits);
    (val * scale).round() / scale
}

fn compute_async_fairness(samples: &[AsyncTaskSample]) -> Option<Value> {
    let mut by_step: BTreeMap<&str, Vec<&AsyncTaskSample>> = BTreeMap::new();
    for s in samples {
        by_step.entry(s.step.as_str()).or_default().push(s);
    }

    let mut best: Option<(bool, f64, f64, usize, Value)> = None;
    for (step, mut list) in by_step {
        let observed = list.len();
        if observed < 10 {
            continue;
        }
        list.sort_by(|a, b| {
            a.submit_ms
                .total_cmp(&b.submit_ms)
                .then_with(|| a.finish_ms.total_cmp(&b.finish_ms))
        });

        let mut ok_durs: Vec<f64> = Vec::new();
        let mut timed_out_count: usize = 0;
        let mut explicit_failed_count: usize = 0;
        for s in &list {
            if s.ok {
                ok_durs.push(s.duration_ms);
            } else if s.timed_out {
                timed_out_count += 1;
            } else {
                explicit_failed_count += 1;
            }
        }
        let ok_count = ok_durs.len();
        ok_durs.sort_by(|a, b| a.total_cmp(b));
        let pct_of = |sorted: &[f64], p: f64| -> Option<f64> {
            if sorted.is_empty() {
                return None;
            }
            let idx = ((sorted.len() as f64 * p).ceil() as usize)
                .saturating_sub(1)
                .min(sorted.len() - 1);
            Some(sorted[idx])
        };
        let ok_p10_ms = pct_of(&ok_durs, 0.10);
        let ok_p50_ms = pct_of(&ok_durs, 0.50);
        let ok_p90_ms = pct_of(&ok_durs, 0.90);
        let ok_spread_ratio = match (ok_p10_ms, ok_p90_ms) {
            (Some(p10), Some(p90)) if p10 > 0.0 => Some(p90 / p10),
            _ => None,
        };
        let gap_ms = (ok_p50_ms.unwrap_or(4000.0) * 0.25).clamp(1000.0, 5000.0);

        let mid = observed / 2;
        let early_timeouts = list[..mid].iter().filter(|s| s.timed_out).count();
        let late_timeouts = list[mid..].iter().filter(|s| s.timed_out).count();
        let early_half_timeout_rate = early_timeouts as f64 / mid.max(1) as f64;
        let late_half_timeout_rate = late_timeouts as f64 / (observed - mid).max(1) as f64;

        // Bound pairwise comparison to <= 1000 uniformly sampled tasks (preserving submit order).
        let max_eval = 1000usize;
        let eval: Vec<&AsyncTaskSample> = if observed <= max_eval {
            list.clone()
        } else {
            (0..max_eval)
                .map(|i| {
                    let idx = (i * (observed - 1)) / (max_eval - 1);
                    list[idx]
                })
                .collect()
        };

        let mut eligible_timed_out: usize = 0;
        let mut overtaken_timed_out: usize = 0;
        let mut ok_compared_pairs: usize = 0;
        let mut ok_overtake_pairs: usize = 0;
        for i in 0..eval.len() {
            let si = eval[i];
            if si.timed_out {
                let mut has_later = false;
                let mut overtaken = false;
                for sj in &eval[(i + 1)..] {
                    if sj.submit_ms >= si.submit_ms + gap_ms {
                        has_later = true;
                        if sj.ok && sj.finish_ms < si.finish_ms {
                            overtaken = true;
                            break;
                        }
                    }
                }
                if has_later {
                    eligible_timed_out += 1;
                    if overtaken {
                        overtaken_timed_out += 1;
                    }
                }
            } else if si.ok {
                for sj in &eval[(i + 1)..] {
                    if sj.ok && sj.submit_ms >= si.submit_ms + gap_ms {
                        ok_compared_pairs += 1;
                        if sj.finish_ms + gap_ms < si.finish_ms {
                            ok_overtake_pairs += 1;
                        }
                    }
                }
            }
        }

        let timed_out_overtaken_ratio = if eligible_timed_out > 0 {
            Some(overtaken_timed_out as f64 / eligible_timed_out as f64)
        } else {
            None
        };
        let ok_overtake_ratio = if ok_compared_pairs > 0 {
            Some(ok_overtake_pairs as f64 / ok_compared_pairs as f64)
        } else {
            None
        };

        let starvation_suspected = (overtaken_timed_out >= 3
            && timed_out_overtaken_ratio.is_some_and(|r| r >= 0.35))
            || (ok_compared_pairs >= 20
                && ok_overtake_ratio.is_some_and(|r| r >= 0.25)
                && ok_spread_ratio.is_some_and(|s| s >= 2.5)
                && ok_p90_ms.is_some_and(|p90| p90 >= 5000.0));

        let payload = json!({
            "step": step,
            "observed": observed,
            "ok_count": ok_count,
            "timed_out_count": timed_out_count,
            "explicit_failed_count": explicit_failed_count,
            "ok_p10_ms": ok_p10_ms.map(|v| round_metric(v, 3)),
            "ok_p50_ms": ok_p50_ms.map(|v| round_metric(v, 3)),
            "ok_p90_ms": ok_p90_ms.map(|v| round_metric(v, 3)),
            "ok_spread_ratio": ok_spread_ratio.map(|v| round_metric(v, 2)),
            "gap_ms": round_metric(gap_ms, 1),
            "eligible_timed_out": eligible_timed_out,
            "overtaken_timed_out": overtaken_timed_out,
            "timed_out_overtaken_ratio": timed_out_overtaken_ratio.map(|v| round_metric(v, 4)),
            "ok_compared_pairs": ok_compared_pairs,
            "ok_overtake_pairs": ok_overtake_pairs,
            "ok_overtake_ratio": ok_overtake_ratio.map(|v| round_metric(v, 4)),
            "early_half_timeout_rate": round_metric(early_half_timeout_rate, 4),
            "late_half_timeout_rate": round_metric(late_half_timeout_rate, 4),
            "starvation_suspected": starvation_suspected,
        });

        let score_a = timed_out_overtaken_ratio.unwrap_or(0.0);
        let score_b = ok_overtake_ratio.unwrap_or(0.0);
        let replace = match &best {
            None => true,
            Some((b_sus, b_a, b_b, b_obs, _)) => {
                (starvation_suspected, score_a, score_b, observed) > (*b_sus, *b_a, *b_b, *b_obs)
            }
        };
        if replace {
            best = Some((starvation_suspected, score_a, score_b, observed, payload));
        }
    }

    best.map(|(_, _, _, _, val)| val)
}

#[derive(Default)]
struct ScopeStats {
    planned_iterations: u64,
    completed_iterations: u64,
    dropped_iterations: u64,
    requests: u64,
    http_failed: u64,
    business_ok_requests: u64,
    business_failed_requests: u64,
    latencies: Vec<f64>,
    ttfb_latencies: Vec<f64>,
    exported_count: u64,
    consumed_count: u64,
    duration_seconds: Option<f64>,
}

struct AggState {
    buckets: BTreeMap<i64, Bucket>,
    steps_order: Vec<String>,
    steps: HashMap<String, StepStats>,
    workloads_order: Vec<String>,
    workloads: HashMap<String, ScopeStats>,
    phases_order: Vec<String>,
    phases: HashMap<String, ScopeStats>,
    latencies: Vec<f64>,
    recent_latencies: VecDeque<f64>,
    blocked: Vec<f64>,
    connecting: Vec<f64>,
    tls: Vec<f64>,
    sending: Vec<f64>,
    waiting: Vec<f64>,
    receiving: Vec<f64>,
    slow_traces: HashMap<String, Vec<SlowTraceSample>>,
    slow_async_traces: HashMap<String, Vec<SlowTraceSample>>,
    dropped_iterations: u64,
    actual_requests: u64,
    http_failed_requests: u64,
    error_counts: BTreeMap<String, (u64, String)>,
    sse_streams_total: u64,
    sse_streams_completed: u64,
    sse_events_total: u64,
    sse_ttfts: Vec<f64>,
    ws_conns_total: u64,
    ws_conns_completed: u64,
    ws_messages_sent: u64,
    ws_messages_received: u64,
    ws_rtts: Vec<f64>,
    biz_ok_reqs: u64,
    biz_fail_reqs: u64,
    biz_ok_iters: u64,
    biz_fail_iters: u64,
    submit_ok: u64,
    submit_failed: u64,
    terminal_ok: u64,
    terminal_failed: u64,
    terminal_timed_out: u64,
    submit_latencies: Vec<f64>,
    completion_latencies: Vec<f64>,
    async_samples: Vec<AsyncTaskSample>,
    peak_vus: Option<usize>,
    run_started: Instant,
    last_http_event: Instant,
    headroom_source: String,
    headroom_samples: BTreeMap<i64, Value>,
    server_telemetry_samples: Vec<ServerTelemetrySample>,
}

impl AggState {
    fn new(now: Instant) -> Self {
        Self {
            buckets: BTreeMap::new(),
            steps_order: Vec::new(),
            steps: HashMap::new(),
            workloads_order: Vec::new(),
            workloads: HashMap::new(),
            phases_order: Vec::new(),
            phases: HashMap::new(),
            latencies: Vec::new(),
            recent_latencies: VecDeque::with_capacity(200),
            blocked: Vec::new(),
            connecting: Vec::new(),
            tls: Vec::new(),
            sending: Vec::new(),
            waiting: Vec::new(),
            receiving: Vec::new(),
            slow_traces: HashMap::new(),
            slow_async_traces: HashMap::new(),
            dropped_iterations: 0,
            actual_requests: 0,
            http_failed_requests: 0,
            error_counts: BTreeMap::new(),
            sse_streams_total: 0,
            sse_streams_completed: 0,
            sse_events_total: 0,
            sse_ttfts: Vec::new(),
            ws_conns_total: 0,
            ws_conns_completed: 0,
            ws_messages_sent: 0,
            ws_messages_received: 0,
            ws_rtts: Vec::new(),
            biz_ok_reqs: 0,
            biz_fail_reqs: 0,
            biz_ok_iters: 0,
            biz_fail_iters: 0,
            submit_ok: 0,
            submit_failed: 0,
            terminal_ok: 0,
            terminal_failed: 0,
            terminal_timed_out: 0,
            submit_latencies: Vec::new(),
            completion_latencies: Vec::new(),
            async_samples: Vec::new(),
            peak_vus: None,
            run_started: now,
            last_http_event: now,
            headroom_source: "unavailable".into(),
            headroom_samples: BTreeMap::new(),
            server_telemetry_samples: Vec::new(),
        }
    }

    fn progress_line(&self, planned_dur_secs: u64, active_vus: usize) -> String {
        let elapsed = self.run_started.elapsed().as_secs_f64().max(0.001);
        let rps = self.actual_requests as f64 / elapsed;
        let err_pct = if self.actual_requests > 0 {
            (self.http_failed_requests as f64 / self.actual_requests as f64) * 100.0
        } else {
            0.0
        };
        let p95_txt = if !self.recent_latencies.is_empty() {
            let mut v: Vec<f64> = self.recent_latencies.iter().copied().collect();
            v.sort_by(|a, b| a.total_cmp(b));
            let idx = ((v.len() as f64 * 0.95).ceil() as usize)
                .saturating_sub(1)
                .min(v.len() - 1);
            format!("{:.1}ms", v[idx])
        } else {
            "—".into()
        };
        let srv_suffix = self
            .server_telemetry_samples
            .last()
            .map(|s| {
                let mut parts = Vec::new();
                if let Some(hc) = s.host_cpu_ratio {
                    parts.push(format!("host {:.0}%", hc * 100.0));
                }
                if let Some(pm) = s.pod_memory_ratio {
                    parts.push(format!("mem {:.0}%", pm * 100.0));
                }
                if parts.is_empty() {
                    String::new()
                } else {
                    format!(" | {}", parts.join(" "))
                }
            })
            .unwrap_or_default();
        format!(
            "[lc] {:>3.0}s/{}s | {:>6.1} rps | P95 {:>7} | err {:>4.1}% | vus {:>3}{srv_suffix}",
            elapsed.min(planned_dur_secs as f64),
            planned_dur_secs,
            rps,
            p95_txt,
            err_pct,
            active_vus
        )
    }

    fn server_telemetry_summary(&self, source: &ServerTelemetrySource) -> Value {
        let max_opt = |f: fn(&ServerTelemetrySample) -> Option<f64>| -> Option<f64> {
            self.server_telemetry_samples
                .iter()
                .filter_map(f)
                .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))))
        };
        let mut out = source.metadata_json();
        out["samples_count"] = json!(self.server_telemetry_samples.len());
        out["peak_host_cpu_ratio"] = json!(max_opt(|s| s.host_cpu_ratio));
        out["peak_pod_cpu_cores"] = json!(max_opt(|s| s.pod_cpu_cores));
        out["peak_pod_cpu_ratio"] = json!(max_opt(|s| s.pod_cpu_ratio));
        out["peak_pod_memory_mib"] = json!(max_opt(|s| s.pod_memory_mib));
        out["peak_pod_memory_ratio"] = json!(max_opt(|s| s.pod_memory_ratio));
        out
    }

    fn record_sse_stream(&mut self, sse: &SseStreamStats) {
        self.sse_streams_total += 1;
        if sse.completed {
            self.sse_streams_completed += 1;
        }
        self.sse_events_total += sse.events;
        if let Some(ttft) = sse.ttft_ms {
            self.sse_ttfts.push(ttft);
        }
    }

    fn record_ws_exchange(&mut self, ws: &WsExchangeStats) {
        self.ws_conns_total += 1;
        if ws.completed {
            self.ws_conns_completed += 1;
        }
        self.ws_messages_sent += ws.messages_sent;
        self.ws_messages_received += ws.messages_received;
        if let Some(rtt) = ws.rtt_ms {
            self.ws_rtts.push(rtt);
        }
    }

    fn record_vu(&mut self, ts: i64, vus: usize) {
        self.peak_vus = Some(self.peak_vus.map_or(vus, |p| p.max(vus)));
        let b = self.buckets.entry(ts).or_default();
        b.peak_vus = Some(b.peak_vus.map_or(vus, |p| p.max(vus)));
    }

    fn record_dropped(&mut self, ts: i64) {
        self.dropped_iterations += 1;
        self.buckets.entry(ts).or_default().dropped_iterations += 1;
    }

    #[allow(clippy::too_many_arguments)]
    fn record_http_request(
        &mut self,
        ts: i64,
        step_name: &str,
        method: &str,
        resp: &HttpResponse,
        biz_ok: Option<bool>,
        trace_id: Option<&str>,
        workload_name: Option<&str>,
        phase_name: Option<&str>,
    ) {
        self.last_http_event = Instant::now();
        let failed = resp.error.is_some() || resp.status.map(|s| s >= 400).unwrap_or(true);
        self.actual_requests += 1;
        if failed {
            self.http_failed_requests += 1;
            if let Some((code, sample)) = classify_request_error(resp) {
                if let Some(entry) = self.error_counts.get_mut(&code) {
                    entry.0 += 1;
                } else if self.error_counts.len() < 64 {
                    self.error_counts.insert(code, (1, sample));
                }
            }
        }
        self.latencies.push(resp.duration_ms);
        if self.recent_latencies.len() == 200 {
            self.recent_latencies.pop_front();
        }
        self.recent_latencies.push_back(resp.duration_ms);
        self.blocked.push(resp.blocked_ms);
        self.connecting.push(resp.connecting_ms);
        self.tls.push(resp.tls_ms);
        self.sending.push(resp.sending_ms);
        self.waiting.push(resp.waiting_ms);
        self.receiving.push(resp.receiving_ms);

        if let Some(tid) = trace_id {
            let list = self.slow_traces.entry(step_name.to_string()).or_default();
            let sample = SlowTraceSample {
                trace_id: tid.to_string(),
                step: step_name.to_string(),
                method: method.to_string(),
                status: resp.status,
                business_ok: biz_ok,
                duration_ms: (resp.duration_ms * 1000.0).round() / 1000.0,
                ttfb_ms: (resp.waiting_ms * 1000.0).round() / 1000.0,
                ts,
                completion_ms: None,
                terminal_ok: None,
                timed_out: None,
            };
            if list.len() < 12 {
                list.push(sample);
            } else if let Some((min_idx, min_item)) = list
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.duration_ms.total_cmp(&b.1.duration_ms))
            {
                if sample.duration_ms > min_item.duration_ms {
                    list[min_idx] = sample;
                }
            }
        }

        let b = self.buckets.entry(ts).or_default();
        b.requests += 1;
        if failed {
            b.http_failed += 1;
        }
        b.latencies.push(resp.duration_ms);
        if let Some(ok) = biz_ok {
            if ok {
                self.biz_ok_reqs += 1;
                b.business_ok_requests += 1;
            } else {
                self.biz_fail_reqs += 1;
                b.business_failed_requests += 1;
            }
        }

        if !self.steps.contains_key(step_name) {
            self.steps_order.push(step_name.to_string());
        }
        let st = self.steps.entry(step_name.to_string()).or_default();
        st.requests += 1;
        if failed {
            st.http_failed += 1;
        }
        st.latencies.push(resp.duration_ms);
        st.ttfb_latencies.push(resp.waiting_ms);
        if let Some(ok) = biz_ok {
            if ok {
                st.business_ok_requests += 1;
            } else {
                st.business_failed_requests += 1;
            }
        }
        if let Some(wname) = workload_name {
            if !self.workloads.contains_key(wname) {
                self.workloads_order.push(wname.to_string());
            }
            let ws = self.workloads.entry(wname.to_string()).or_default();
            ws.requests += 1;
            if failed {
                ws.http_failed += 1;
            }
            ws.latencies.push(resp.duration_ms);
            ws.ttfb_latencies.push(resp.waiting_ms);
            if let Some(ok) = biz_ok {
                if ok {
                    ws.business_ok_requests += 1;
                } else {
                    ws.business_failed_requests += 1;
                }
            }
        }
        if let Some(pname) = phase_name {
            if !self.phases.contains_key(pname) {
                self.phases_order.push(pname.to_string());
            }
            let ps = self.phases.entry(pname.to_string()).or_default();
            ps.requests += 1;
            if failed {
                ps.http_failed += 1;
            }
            ps.latencies.push(resp.duration_ms);
            ps.ttfb_latencies.push(resp.waiting_ms);
            if let Some(ok) = biz_ok {
                if ok {
                    ps.business_ok_requests += 1;
                } else {
                    ps.business_failed_requests += 1;
                }
            }
        }
    }

    fn record_workload_planned(&mut self, name: &str, planned: u64) {
        if !self.workloads.contains_key(name) {
            self.workloads_order.push(name.to_string());
        }
        self.workloads
            .entry(name.to_string())
            .or_default()
            .planned_iterations = planned;
    }

    fn record_workload_iter(&mut self, name: &str) {
        if !self.workloads.contains_key(name) {
            self.workloads_order.push(name.to_string());
        }
        self.workloads
            .entry(name.to_string())
            .or_default()
            .completed_iterations += 1;
    }

    fn record_workload_dropped(&mut self, name: &str) {
        if !self.workloads.contains_key(name) {
            self.workloads_order.push(name.to_string());
        }
        self.workloads
            .entry(name.to_string())
            .or_default()
            .dropped_iterations += 1;
    }

    fn record_phase_meta(
        &mut self,
        name: &str,
        planned: u64,
        consumed: u64,
        exported: u64,
        duration_s: f64,
    ) {
        if !self.phases.contains_key(name) {
            self.phases_order.push(name.to_string());
        }
        let ps = self.phases.entry(name.to_string()).or_default();
        ps.planned_iterations = planned;
        ps.consumed_count = consumed;
        ps.exported_count = exported;
        ps.duration_seconds = Some((duration_s * 1000.0).round() / 1000.0);
    }

    fn record_phase_iter(&mut self, name: &str) {
        if !self.phases.contains_key(name) {
            self.phases_order.push(name.to_string());
        }
        self.phases
            .entry(name.to_string())
            .or_default()
            .completed_iterations += 1;
    }

    fn record_phase_dropped(&mut self, name: &str) {
        if !self.phases.contains_key(name) {
            self.phases_order.push(name.to_string());
        }
        self.phases
            .entry(name.to_string())
            .or_default()
            .dropped_iterations += 1;
    }

    fn record_iteration(&mut self, ts: i64, ok: bool) {
        let b = self.buckets.entry(ts).or_default();
        b.iterations += 1;
        if ok {
            self.biz_ok_iters += 1;
            b.business_ok_iterations += 1;
        } else {
            self.biz_fail_iters += 1;
            b.business_failed_iterations += 1;
        }
    }

    fn record_l2_submit(&mut self, ok: bool, duration_ms: f64) {
        if ok {
            self.submit_ok += 1;
        } else {
            self.submit_failed += 1;
        }
        self.submit_latencies.push(duration_ms);
    }

    fn record_l2_terminal(&mut self, ok: bool, completion_ms: f64) {
        if ok {
            self.terminal_ok += 1;
        } else {
            self.terminal_failed += 1;
        }
        self.completion_latencies.push(completion_ms);
    }

    fn record_l2_async_terminal(
        &mut self,
        step: &str,
        submit_ok: bool,
        submit_offset_ms: f64,
        term_ok: bool,
        timed_out: bool,
        completion_ms: f64,
    ) {
        self.record_l2_terminal(term_ok, completion_ms);
        if timed_out {
            self.terminal_timed_out += 1;
        }
        if submit_ok {
            self.async_samples.push(AsyncTaskSample {
                step: step.to_string(),
                submit_ms: submit_offset_ms,
                finish_ms: submit_offset_ms + completion_ms,
                duration_ms: completion_ms,
                ok: term_ok,
                timed_out,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_l2_async_trace(
        &mut self,
        ts: i64,
        step_name: &str,
        method: &str,
        resp: &HttpResponse,
        submit_ok: bool,
        term_ok: bool,
        timed_out: bool,
        completion_ms: f64,
        trace_id: Option<&str>,
    ) {
        let Some(tid) = trace_id else {
            return;
        };
        if !submit_ok {
            return;
        }
        let sample = SlowTraceSample {
            trace_id: tid.to_string(),
            step: step_name.to_string(),
            method: method.to_string(),
            status: resp.status,
            business_ok: Some(submit_ok),
            duration_ms: (resp.duration_ms * 1000.0).round() / 1000.0,
            ttfb_ms: (resp.waiting_ms * 1000.0).round() / 1000.0,
            ts,
            completion_ms: Some((completion_ms * 1000.0).round() / 1000.0),
            terminal_ok: Some(term_ok),
            timed_out: Some(timed_out),
        };
        let rank = |s: &SlowTraceSample| {
            (
                s.timed_out.unwrap_or(false),
                !s.terminal_ok.unwrap_or(true),
                s.completion_ms.unwrap_or(0.0).to_bits(),
            )
        };
        let list = self
            .slow_async_traces
            .entry(step_name.to_string())
            .or_default();
        if list.len() < 12 {
            list.push(sample);
        } else if let Some((min_idx, min_item)) = list
            .iter()
            .enumerate()
            .min_by(|a, b| rank(a.1).cmp(&rank(b.1)))
        {
            if rank(&sample) > rank(min_item) {
                list[min_idx] = sample;
            }
        }
    }

    fn check_guards(&self, policy: &RunPolicy) -> Option<&'static str> {
        if let Some(max_err) = policy.max_error_rate {
            if self.actual_requests > 0
                && (self.http_failed_requests as f64 / self.actual_requests as f64) > max_err
            {
                return Some("error_rate");
            }
        }
        if let Some(max_p95) = policy.max_p95_latency_ms {
            if self.recent_latencies.len() >= policy.min_latency_samples {
                let mut v: Vec<f64> = self.recent_latencies.iter().copied().collect();
                v.sort_by(|a, b| a.total_cmp(b));
                let idx = ((v.len() as f64 * 0.95).ceil() as usize)
                    .saturating_sub(1)
                    .min(v.len() - 1);
                if v[idx] > max_p95 {
                    return Some("latency_p95");
                }
            }
        }
        if let Some(max_term) = policy.max_terminal_failure_rate {
            let tot = self.terminal_ok + self.terminal_failed;
            if tot > 0 && (self.terminal_failed as f64 / tot as f64) > max_term {
                return Some("terminal_failure_rate");
            }
        }
        None
    }

    fn snapshot(&self) -> (Value, Value, Value, Value) {
        let completed_iters = self.biz_ok_iters + self.biz_fail_iters;
        let mut summary = json!({
            "completed_iterations": completed_iters,
            "dropped_iterations": self.dropped_iterations,
            "actual_requests": self.actual_requests,
            "http_failed_requests": self.http_failed_requests,
            "business_ok_requests": self.biz_ok_reqs,
            "business_failed_requests": self.biz_fail_reqs,
            "business_ok_iterations": self.biz_ok_iters,
            "business_failed_iterations": self.biz_fail_iters,
            "peak_vus": self.peak_vus,
            "latency_ms": latency_summary(&self.latencies),
            "timing_breakdown_ms": {
                "blocked": latency_summary(&self.blocked),
                "connecting": latency_summary(&self.connecting),
                "tls_handshaking": latency_summary(&self.tls),
                "sending": latency_summary(&self.sending),
                "waiting": latency_summary(&self.waiting),
                "receiving": latency_summary(&self.receiving),
            },
        });
        if self.sse_streams_total > 0 {
            let comp_rate = (self.sse_streams_completed as f64 / self.sse_streams_total as f64
                * 10000.0)
                .round()
                / 10000.0;
            let avg_events = (self.sse_events_total as f64 / self.sse_streams_total as f64 * 100.0)
                .round()
                / 100.0;
            summary["sse_metrics"] = json!({
                "streams_total": self.sse_streams_total,
                "streams_completed": self.sse_streams_completed,
                "stream_completion_rate": comp_rate,
                "events_total": self.sse_events_total,
                "avg_events_per_stream": avg_events,
                "ttft_ms": latency_summary(&self.sse_ttfts),
            });
        }
        if self.ws_conns_total > 0 {
            let comp_rate = (self.ws_conns_completed as f64 / self.ws_conns_total as f64 * 10000.0)
                .round()
                / 10000.0;
            summary["websocket_metrics"] = json!({
                "connections_total": self.ws_conns_total,
                "connections_completed": self.ws_conns_completed,
                "connection_completion_rate": comp_rate,
                "messages_sent": self.ws_messages_sent,
                "messages_received": self.ws_messages_received,
                "rtt_ms": latency_summary(&self.ws_rtts),
            });
        }
        if !self.error_counts.is_empty() {
            let mut items: Vec<(&String, &(u64, String))> = self.error_counts.iter().collect();
            items.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| a.0.cmp(b.0)));
            let breakdown: Vec<Value> = items
                .into_iter()
                .take(10)
                .map(|(code, (count, sample))| {
                    json!({
                        "code": code,
                        "count": count,
                        "sample": sample,
                    })
                })
                .collect();
            summary["error_breakdown"] = Value::Array(breakdown);
        }
        if !self.steps_order.is_empty() {
            let by_step: Vec<Value> = self
                .steps_order
                .iter()
                .filter_map(|name| {
                    let st = self.steps.get(name)?;
                    let biz_tot = st.business_ok_requests + st.business_failed_requests;
                    Some(json!({
                        "name": name,
                        "requests": st.requests,
                        "request_share": if self.actual_requests > 0 { Some((st.requests as f64 / self.actual_requests as f64 * 10000.0).round() / 10000.0) } else { None },
                        "http_failed": st.http_failed,
                        "http_error_rate": if st.requests > 0 { Some((st.http_failed as f64 / st.requests as f64 * 10000.0).round() / 10000.0) } else { None },
                        "business_ok_requests": st.business_ok_requests,
                        "business_failed_requests": st.business_failed_requests,
                        "business_request_success_rate": if biz_tot > 0 { Some((st.business_ok_requests as f64 / biz_tot as f64 * 10000.0).round() / 10000.0) } else { None },
                        "latency_ms": latency_summary(&st.latencies),
                        "ttfb_ms": latency_summary(&st.ttfb_latencies),
                    }))
                })
                .collect();
            summary["by_step"] = Value::Array(by_step);
        }
        if !self.workloads_order.is_empty() {
            let by_wl: Vec<Value> = self
                .workloads_order
                .iter()
                .filter_map(|name| {
                    let ws = self.workloads.get(name)?;
                    let biz_tot = ws.business_ok_requests + ws.business_failed_requests;
                    Some(json!({
                        "name": name,
                        "planned_iterations": ws.planned_iterations,
                        "completed_iterations": ws.completed_iterations,
                        "dropped_iterations": ws.dropped_iterations,
                        "requests": ws.requests,
                        "request_share": if self.actual_requests > 0 { Some((ws.requests as f64 / self.actual_requests as f64 * 10000.0).round() / 10000.0) } else { None },
                        "http_failed": ws.http_failed,
                        "http_error_rate": if ws.requests > 0 { Some((ws.http_failed as f64 / ws.requests as f64 * 10000.0).round() / 10000.0) } else { None },
                        "business_ok_requests": ws.business_ok_requests,
                        "business_failed_requests": ws.business_failed_requests,
                        "business_request_success_rate": if biz_tot > 0 { Some((ws.business_ok_requests as f64 / biz_tot as f64 * 10000.0).round() / 10000.0) } else { None },
                        "latency_ms": latency_summary(&ws.latencies),
                        "ttfb_ms": latency_summary(&ws.ttfb_latencies),
                    }))
                })
                .collect();
            summary["by_workload"] = Value::Array(by_wl);
        }
        if !self.phases_order.is_empty() {
            let by_ph: Vec<Value> = self
                .phases_order
                .iter()
                .filter_map(|name| {
                    let ps = self.phases.get(name)?;
                    let biz_tot = ps.business_ok_requests + ps.business_failed_requests;
                    Some(json!({
                        "name": name,
                        "planned_iterations": ps.planned_iterations,
                        "completed_iterations": ps.completed_iterations,
                        "dropped_iterations": ps.dropped_iterations,
                        "consumed_count": ps.consumed_count,
                        "exported_count": ps.exported_count,
                        "duration_seconds": ps.duration_seconds,
                        "requests": ps.requests,
                        "http_failed": ps.http_failed,
                        "http_error_rate": if ps.requests > 0 { Some((ps.http_failed as f64 / ps.requests as f64 * 10000.0).round() / 10000.0) } else { None },
                        "business_ok_requests": ps.business_ok_requests,
                        "business_failed_requests": ps.business_failed_requests,
                        "business_request_success_rate": if biz_tot > 0 { Some((ps.business_ok_requests as f64 / biz_tot as f64 * 10000.0).round() / 10000.0) } else { None },
                        "latency_ms": latency_summary(&ps.latencies),
                        "ttfb_ms": latency_summary(&ps.ttfb_latencies),
                    }))
                })
                .collect();
            summary["by_phase"] = Value::Array(by_ph);
        }
        if !self.slow_traces.is_empty() || !self.slow_async_traces.is_empty() {
            let mut async_slow: Vec<SlowTraceSample> = self
                .slow_async_traces
                .values()
                .flat_map(|v| v.iter().cloned())
                .collect();
            async_slow.sort_by(|a, b| {
                b.timed_out
                    .unwrap_or(false)
                    .cmp(&a.timed_out.unwrap_or(false))
                    .then_with(|| {
                        (!b.terminal_ok.unwrap_or(true)).cmp(&(!a.terminal_ok.unwrap_or(true)))
                    })
                    .then_with(|| {
                        b.completion_ms
                            .unwrap_or(0.0)
                            .total_cmp(&a.completion_ms.unwrap_or(0.0))
                    })
            });
            let mut http_slow: Vec<SlowTraceSample> = self
                .slow_traces
                .values()
                .flat_map(|v| v.iter().cloned())
                .collect();
            http_slow.sort_by(|a, b| b.duration_ms.total_cmp(&a.duration_ms));

            let mut merged: Vec<SlowTraceSample> = Vec::with_capacity(20);
            let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            let async_quota = if async_slow.is_empty() { 0 } else { 10 };
            for s in async_slow.into_iter().take(async_quota) {
                if seen.insert(s.trace_id.clone()) {
                    merged.push(s);
                }
            }
            for s in http_slow {
                if merged.len() >= 20 {
                    break;
                }
                if seen.insert(s.trace_id.clone()) {
                    merged.push(s);
                }
            }
            summary["slow_traces"] = Value::Array(
                merged
                    .into_iter()
                    .map(|s| {
                        let mut obj = json!({
                            "trace_id": s.trace_id,
                            "step": s.step,
                            "method": s.method,
                            "status": s.status,
                            "business_ok": s.business_ok,
                            "duration_ms": s.duration_ms,
                            "ttfb_ms": s.ttfb_ms,
                            "ts": s.ts,
                        });
                        if let Some(comp) = s.completion_ms {
                            obj["completion_ms"] = json!(comp);
                        }
                        if let Some(tok) = s.terminal_ok {
                            obj["terminal_ok"] = json!(tok);
                        }
                        if let Some(to) = s.timed_out {
                            obj["timed_out"] = json!(to);
                        }
                        obj
                    })
                    .collect(),
            );
        }
        if self.submit_ok + self.submit_failed + self.terminal_ok + self.terminal_failed > 0 {
            let sub_tot = self.submit_ok + self.submit_failed;
            let term_tot = self.terminal_ok + self.terminal_failed;
            let mut l2m = json!({
                "submit_ok": self.submit_ok,
                "submit_failed": self.submit_failed,
                "submit_success_rate": if sub_tot > 0 { Some((self.submit_ok as f64 / sub_tot as f64 * 10000.0).round() / 10000.0) } else { None },
                "terminal_ok": self.terminal_ok,
                "terminal_failed": self.terminal_failed,
                "terminal_timed_out": self.terminal_timed_out,
                "terminal_success_rate": if term_tot > 0 { Some((self.terminal_ok as f64 / term_tot as f64 * 10000.0).round() / 10000.0) } else { None },
                "submit_latency_ms": latency_summary(&self.submit_latencies),
                "completion_latency_ms": latency_summary(&self.completion_latencies),
            });
            if let Some(fairness) = compute_async_fairness(&self.async_samples) {
                l2m["async_fairness"] = fairness;
            }
            summary["l2_metrics"] = l2m;
        }
        let buckets: Vec<Value> = self
            .buckets
            .iter()
            .map(|(ts, b)| {
                let comp = b.business_ok_iterations + b.business_failed_iterations;
                let mut obj = json!({
                    "ts": ts,
                    "iterations": if comp > 0 { comp } else { b.iterations },
                    "dropped_iterations": b.dropped_iterations,
                    "requests": b.requests,
                    "http_failed": b.http_failed,
                    "business_ok_requests": b.business_ok_requests,
                    "business_failed_requests": b.business_failed_requests,
                    "business_ok_iterations": b.business_ok_iterations,
                    "business_failed_iterations": b.business_failed_iterations,
                    "peak_vus": b.peak_vus,
                    "latency_ms": latency_summary(&b.latencies),
                });
                if !b.latencies.is_empty() {
                    obj["hist"] = LogLinearHistogram::from_samples(&b.latencies).to_json();
                }
                obj
            })
            .collect();
        let mut histograms = json!({
            "overall": LogLinearHistogram::from_samples(&self.latencies).to_json(),
            "timing_breakdown": {
                "blocked": LogLinearHistogram::from_samples(&self.blocked).to_json(),
                "connecting": LogLinearHistogram::from_samples(&self.connecting).to_json(),
                "tls_handshaking": LogLinearHistogram::from_samples(&self.tls).to_json(),
                "sending": LogLinearHistogram::from_samples(&self.sending).to_json(),
                "waiting": LogLinearHistogram::from_samples(&self.waiting).to_json(),
                "receiving": LogLinearHistogram::from_samples(&self.receiving).to_json(),
            },
        });
        if !self.steps_order.is_empty() {
            let mut m = Map::new();
            for name in &self.steps_order {
                if let Some(st) = self.steps.get(name) {
                    m.insert(
                        name.clone(),
                        json!({
                            "latency_ms": LogLinearHistogram::from_samples(&st.latencies).to_json(),
                            "ttfb_ms": LogLinearHistogram::from_samples(&st.ttfb_latencies).to_json(),
                        }),
                    );
                }
            }
            histograms["by_step"] = Value::Object(m);
        }
        if !self.workloads_order.is_empty() {
            let mut m = Map::new();
            for name in &self.workloads_order {
                if let Some(ws) = self.workloads.get(name) {
                    m.insert(
                        name.clone(),
                        json!({
                            "latency_ms": LogLinearHistogram::from_samples(&ws.latencies).to_json(),
                            "ttfb_ms": LogLinearHistogram::from_samples(&ws.ttfb_latencies).to_json(),
                        }),
                    );
                }
            }
            histograms["by_workload"] = Value::Object(m);
        }
        if !self.phases_order.is_empty() {
            let mut m = Map::new();
            for name in &self.phases_order {
                if let Some(ps) = self.phases.get(name) {
                    m.insert(
                        name.clone(),
                        json!({
                            "latency_ms": LogLinearHistogram::from_samples(&ps.latencies).to_json(),
                            "ttfb_ms": LogLinearHistogram::from_samples(&ps.ttfb_latencies).to_json(),
                        }),
                    );
                }
            }
            histograms["by_phase"] = Value::Object(m);
        }
        if !self.submit_latencies.is_empty() {
            histograms["l2_submit"] =
                LogLinearHistogram::from_samples(&self.submit_latencies).to_json();
        }
        if !self.completion_latencies.is_empty() {
            histograms["l2_completion"] =
                LogLinearHistogram::from_samples(&self.completion_latencies).to_json();
        }
        let headroom = json!({
            "source": self.headroom_source,
            "samples": self.headroom_samples.values().cloned().collect::<Vec<_>>(),
        });
        (summary, Value::Array(buckets), headroom, histograms)
    }
}

struct HeadroomSampler {
    prev_cpu: Option<(u64, u64)>,
}

impl HeadroomSampler {
    fn new() -> Self {
        Self { prev_cpu: None }
    }

    fn sample(&mut self, ts: i64) -> Option<(String, Value)> {
        if let Some(s) = self.sample_procfs(ts) {
            return Some(("procfs".into(), s));
        }
        #[cfg(unix)]
        {
            let mut loads = [0.0_f64; 3];
            let rc = unsafe { libc::getloadavg(loads.as_mut_ptr(), 3) };
            let cpus = std::thread::available_parallelism()
                .map(|n| n.get() as f64)
                .unwrap_or(0.0);
            if rc >= 1 && cpus > 0.0 && loads[0].is_finite() && loads[0] >= 0.0 {
                let ratio = ((loads[0] / cpus).min(1.0) * 10000.0).round() / 10000.0;
                return Some((
                    "posix-loadavg".into(),
                    json!({"ts": ts, "cpu_ratio": ratio, "memory_ratio": Value::Null}),
                ));
            }
        }
        None
    }

    fn sample_procfs(&mut self, ts: i64) -> Option<Value> {
        let cpu_now = fs::read_to_string("/proc/stat").ok().and_then(|txt| {
            let line = txt.lines().next()?;
            let mut parts = line.split_whitespace();
            if parts.next()? != "cpu" {
                return None;
            }
            let vals: Vec<u64> = parts.filter_map(|p| p.parse().ok()).collect();
            if vals.len() < 4 {
                return None;
            }
            let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
            let total: u64 = vals.iter().sum();
            Some((total, idle))
        });
        let mem_ratio = fs::read_to_string("/proc/meminfo").ok().and_then(|txt| {
            let mut total: Option<u64> = None;
            let mut avail: Option<u64> = None;
            for line in txt.lines() {
                if let Some(rest) = line.strip_prefix("MemTotal:") {
                    total = rest.split_whitespace().next().and_then(|v| v.parse().ok());
                } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                    avail = rest.split_whitespace().next().and_then(|v| v.parse().ok());
                }
            }
            let (t, a) = (total?, avail?);
            if t == 0 || a > t {
                return None;
            }
            Some((((t - a) as f64 / t as f64) * 10000.0).round() / 10000.0)
        });
        let mut cpu_ratio = None;
        if let Some(now) = cpu_now {
            if let Some(prev) = self.prev_cpu {
                let dt = now.0.saturating_sub(prev.0);
                let di = now.1.saturating_sub(prev.1);
                if dt > 0 {
                    let busy = dt.saturating_sub(di) as f64 / dt as f64;
                    cpu_ratio = Some((busy.min(1.0) * 10000.0).round() / 10000.0);
                }
            }
            self.prev_cpu = Some(now);
        }
        if cpu_ratio.is_none() && mem_ratio.is_none() {
            return None;
        }
        Some(json!({"ts": ts, "cpu_ratio": cpu_ratio, "memory_ratio": mem_ratio}))
    }
}

fn unix_secs_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn unix_secs_i64() -> i64 {
    unix_secs_f64().floor() as i64
}

pub struct RunOutcome {
    pub descriptor: Value,
    pub metrics_doc: Option<Value>,
    pub exit_code: u8,
}

#[allow(clippy::too_many_arguments)]
async fn execute_step(
    execution: &Value,
    step: &Value,
    run_id: &str,
    iter: u64,
    vu_id: usize,
    trace_id: &str,
    extracted: &mut HashMap<String, String>,
    agg: &Arc<Mutex<AggState>>,
    is_write_lvl: bool,
    marker_header: Option<&str>,
    corr_header: Option<&str>,
    pool: Option<&HttpConnPool>,
    tls: &TlsContext,
    trace_w3c: bool,
    workload_name: Option<&str>,
    phase_name: Option<&str>,
) -> bool {
    let step_name = step["name"].as_str().unwrap_or("step");
    let method_str = step["method"].as_str().unwrap_or("GET");
    let base_url = execution["base_url"].as_str().unwrap_or("");
    let raw_path = step["path"].as_str().unwrap_or("/");
    let path = if is_write_lvl {
        fill_template_str(raw_path, run_id, iter, vu_id, trace_id, extracted)
    } else {
        raw_path.to_string()
    };
    let url = build_url_with_query(
        base_url,
        &path,
        step.get("query").and_then(|v| v.as_object()),
    );
    let mut headers = resolve_runtime_headers(execution, Some(step));
    append_safe_headers(
        &mut headers,
        step,
        is_write_lvl,
        run_id,
        iter,
        vu_id,
        trace_id,
        extracted,
        None,
    );
    if let Some(mh) = marker_header {
        headers.push((mh.to_string(), run_id.to_string()));
    }
    if let Some(ch) = corr_header {
        headers.push((ch.to_string(), trace_id.to_string()));
    }
    let w3c_trace_id = if trace_w3c
        && !headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("traceparent"))
    {
        let (tid, tp) = new_w3c_traceparent();
        headers.push(("traceparent".into(), tp));
        Some(tid)
    } else {
        None
    };
    let protocol = step["protocol"].as_str().unwrap_or("http1");
    let has_ct = headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-type"));
    let body_bytes = if protocol == "grpc" {
        let (raw_payload, default_ct) =
            if let Some(b64) = step.get("body_base64").and_then(|v| v.as_str()) {
                (
                    crate::grpc::decode_base64(b64).unwrap_or_default(),
                    "application/grpc",
                )
            } else if let Some(b) = step.get("body").filter(|v| !v.is_null()) {
                let payload_val = if is_write_lvl {
                    fill_template(b, run_id, iter, vu_id, trace_id, extracted)
                } else {
                    b.clone()
                };
                (
                    serde_json::to_vec(&payload_val).unwrap_or_default(),
                    "application/grpc+json",
                )
            } else {
                (Vec::new(), "application/grpc")
            };
        if !has_ct {
            headers.push(("content-type".into(), default_ct.into()));
        }
        Some(crate::grpc::encode_grpc_frame(&raw_payload).unwrap_or_default())
    } else if is_write_lvl || protocol == "sse" || protocol == "websocket" {
        step.get("body").filter(|v| !v.is_null()).map(|b| {
            if !has_ct && protocol != "websocket" {
                headers.push(("Content-Type".into(), "application/json".into()));
            }
            let filled = if is_write_lvl {
                fill_template(b, run_id, iter, vu_id, trace_id, extracted)
            } else {
                b.clone()
            };
            serde_json::to_vec(&filled).unwrap_or_default()
        })
    } else {
        None
    };

    let t_submit = Instant::now();
    let (resp, sse_stats, ws_stats) = if protocol == "sse" {
        let max_ev = step.get("sse_max_events").and_then(|v| v.as_u64());
        let done_marker = step
            .get("sse_done_marker")
            .and_then(|v| v.as_str())
            .unwrap_or("[DONE]");
        let (r, st) = send_timed_sse_with_tls(
            method_str,
            &url,
            &headers,
            body_bytes,
            max_ev,
            done_marker,
            Duration::from_secs(60),
            tls,
        )
        .await;
        (r, Some(st), None)
    } else if protocol == "websocket" {
        let rounds = step
            .get("ws_messages")
            .and_then(|v| v.as_u64())
            .unwrap_or(1);
        let payload_text = body_bytes
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_else(|| r#"{"ping":"loadcompass"}"#.to_string());
        let (r, wst) = send_timed_ws_with_tls(
            &url,
            &headers,
            payload_text,
            rounds,
            Duration::from_secs(30),
            tls,
        )
        .await;
        (r, None, Some(wst))
    } else {
        (
            send_timed_http_protocol_with_tls(
                protocol,
                method_str,
                &url,
                &headers,
                body_bytes,
                Duration::from_secs(30),
                pool,
                tls,
            )
            .await,
            None,
            None,
        )
    };
    let assertions = step["assertions"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let ok = check_assertions_with_sse(&resp, assertions, sse_stats.as_ref());
    let ts = unix_secs_i64();
    {
        let mut st = agg.lock().unwrap();
        if let Some(ref sse) = sse_stats {
            st.record_sse_stream(sse);
        }
        if let Some(ref ws) = ws_stats {
            st.record_ws_exchange(ws);
        }
        st.record_http_request(
            ts,
            step_name,
            method_str,
            &resp,
            Some(ok),
            w3c_trace_id.as_deref(),
            workload_name,
            phase_name,
        );
    }

    if !is_write_lvl {
        return ok;
    }

    if let Some(ext_map) = step.get("extract").and_then(|v| v.as_object()) {
        if let Ok(doc) = serde_json::from_slice::<Value>(&resp.body) {
            for (var, jp) in ext_map {
                if let Some(val) = jp.as_str().and_then(|p| extract_json_path(&doc, p)) {
                    let s = match val {
                        Value::String(st) => st.clone(),
                        other => other.to_string(),
                    };
                    extracted.insert(var.clone(), s);
                }
            }
        }
    }

    let eff = step["effect"].as_str().unwrap_or("read");
    if eff == "write" {
        let mut st = agg.lock().unwrap();
        st.record_l2_submit(ok, resp.duration_ms);
        st.record_l2_terminal(ok, resp.duration_ms);
        return ok;
    }
    if eff == "async" {
        if let Some(poll) = step.get("poll").and_then(|v| v.as_object()) {
            let submit_offset_ms = {
                let mut st = agg.lock().unwrap();
                st.record_l2_submit(ok, resp.duration_ms);
                t_submit
                    .saturating_duration_since(st.run_started)
                    .as_secs_f64()
                    * 1000.0
            };
            let mut term_ok = false;
            let mut timed_out = false;
            if ok {
                let interval_ms = poll["interval_ms"].as_u64().unwrap_or(200);
                let timeout_ms = poll["timeout_ms"].as_u64().unwrap_or(10_000);
                let status_path = poll["status_path"].as_str().unwrap_or("$.status");
                let done_vals = poll["done_values"].as_array().cloned().unwrap_or_default();
                let fail_vals = poll["failed_values"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let p_path = fill_template_str(
                    poll["path"].as_str().unwrap_or("/"),
                    run_id,
                    iter,
                    vu_id,
                    trace_id,
                    extracted,
                );
                let p_url = build_url_with_query(
                    base_url,
                    &p_path,
                    poll.get("query").and_then(|v| v.as_object()),
                );
                let mut p_headers = resolve_runtime_headers(execution, Some(step));
                if let Some(mh) = marker_header {
                    p_headers.push((mh.to_string(), run_id.to_string()));
                }
                if let Some(ch) = corr_header {
                    p_headers.push((ch.to_string(), trace_id.to_string()));
                }

                let mut settled = false;
                while t_submit.elapsed().as_millis() < timeout_ms as u128 {
                    let presp = send_timed_http_with_pool_and_tls(
                        "GET",
                        &p_url,
                        &p_headers,
                        None,
                        Duration::from_secs(10),
                        pool,
                        tls,
                    )
                    .await;
                    if let Ok(pdoc) = serde_json::from_slice::<Value>(&presp.body) {
                        if let Some(sv) = extract_json_path(&pdoc, status_path) {
                            if done_vals.contains(sv) {
                                term_ok = true;
                                settled = true;
                                break;
                            }
                            if fail_vals.contains(sv) {
                                term_ok = false;
                                settled = true;
                                break;
                            }
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(interval_ms)).await;
                }
                if !settled {
                    timed_out = true;
                    if let Some(cancel) = poll.get("cancel").and_then(|v| v.as_object()) {
                        let c_path = fill_template_str(
                            cancel["path"].as_str().unwrap_or("/"),
                            run_id,
                            iter,
                            vu_id,
                            trace_id,
                            extracted,
                        );
                        let c_url = build_url_with_query(base_url, &c_path, None);
                        let mut c_hdrs = p_headers.clone();
                        append_safe_headers(
                            &mut c_hdrs,
                            &Value::Object(cancel.clone()),
                            true,
                            run_id,
                            iter,
                            vu_id,
                            trace_id,
                            extracted,
                            None,
                        );
                        let c_body = cancel.get("body").map(|b| {
                            c_hdrs.push(("Content-Type".into(), "application/json".into()));
                            serde_json::to_vec(&fill_template(
                                b, run_id, iter, vu_id, trace_id, extracted,
                            ))
                            .unwrap_or_default()
                        });
                        let _ = send_timed_http_with_pool_and_tls(
                            cancel["method"].as_str().unwrap_or("POST"),
                            &c_url,
                            &c_hdrs,
                            c_body,
                            Duration::from_secs(5),
                            None,
                            tls,
                        )
                        .await;
                    }
                }
            }
            let comp_ms = t_submit.elapsed().as_secs_f64() * 1000.0;
            let mut st = agg.lock().unwrap();
            st.record_l2_async_terminal(
                step_name,
                ok,
                submit_offset_ms,
                term_ok,
                timed_out,
                comp_ms,
            );
            st.record_l2_async_trace(
                ts,
                step_name,
                method_str,
                &resp,
                ok,
                term_ok,
                timed_out,
                comp_ms,
                w3c_trace_id.as_deref(),
            );
            return term_ok;
        }
    }
    ok
}

pub async fn run_execution(
    execution: &Value,
    run_id: &str,
    policy: &RunPolicy,
    dry_run: bool,
) -> RunOutcome {
    let level = execution
        .get("level")
        .and_then(|v| v.as_str())
        .unwrap_or("L1");
    let is_l2 = matches!(level, "L2" | "L3");
    let is_l3 = level == "L3";

    let mut descriptor = execution.clone();
    descriptor["run"] = json!(run_id);
    descriptor["engine"] = json!("loadcompass-native-rust");
    descriptor["keep_alive"] = json!(policy.keep_alive);
    descriptor["trace_w3c"] = json!(policy.trace_w3c);
    if !policy.runtime_params.is_empty() {
        descriptor["runtime_params"] = json!(policy.runtime_params);
    }
    let mut monitoring = json!({
        "max_error_rate": policy.max_error_rate,
        "max_stale_seconds": policy.max_stale_seconds,
        "max_p95_latency_ms": policy.max_p95_latency_ms,
        "max_terminal_failure_rate": policy.max_terminal_failure_rate,
        "stop_file": policy.stop_file.is_some(),
        "poll_interval": policy.poll_interval,
    });
    if let Some(ref sg) = policy.server_guard {
        monitoring["max_host_cpu_ratio"] = json!(sg.max_host_cpu_ratio);
        monitoring["max_pod_memory_ratio"] = json!(sg.max_pod_memory_ratio);
        monitoring["telemetry_source"] = json!(sg.source.source_label());
    }
    descriptor["monitoring"] = monitoring;
    descriptor["window"] = Value::Null;
    descriptor["metrics_file"] = Value::Null;
    descriptor["summary"] = Value::Null;

    if dry_run {
        descriptor["status"] = json!("dry-run");
        return RunOutcome {
            descriptor,
            metrics_doc: None,
            exit_code: 0,
        };
    }

    if let Some(sf) = &policy.stop_file {
        if sf.exists() {
            descriptor["status"] = json!("stopped");
            descriptor["reason"] = json!("stop_file");
            return RunOutcome {
                descriptor,
                metrics_doc: None,
                exit_code: 5,
            };
        }
    }

    let tls_ctx = match TlsContext::from_ca_cert(policy.ca_cert.as_deref()) {
        Ok(t) => t,
        Err(e) => {
            descriptor["status"] = json!("failed");
            descriptor["reason"] = json!("tls_config_error");
            descriptor["error"] = json!(e);
            return RunOutcome {
                descriptor,
                metrics_doc: None,
                exit_code: 2,
            };
        }
    };

    // L2 / L3 pre-flight probes (zero load if any probe fails!)
    let mut l2_lifecycle = Value::Null;
    let mut l3_chain = Value::Null;
    if is_l2 {
        let probe = run_misrouting_probe_with_tls(execution, &tls_ctx).await;
        let drain_s = execution["load"]["drain_timeout_seconds"]
            .as_u64()
            .unwrap_or(30);
        l2_lifecycle = json!({
            "misrouting_probe": probe,
            "isolation_dependencies": execution["isolation"]["dependencies"],
            "drain": {"drain_timeout_seconds": drain_s, "drained_cleanly": Value::Null},
            "cleanup": {"attempted": false, "passed": false, "status": Value::Null, "error": Value::Null},
            "residue_check": {"attempted": false, "passed": false, "status": Value::Null, "remaining": Value::Null, "error": Value::Null},
        });
        descriptor["l2_lifecycle"] = l2_lifecycle.clone();
        if probe["passed"].as_bool() != Some(true) {
            descriptor["status"] = json!("failed");
            descriptor["reason"] = json!("misrouting_probe_failed");
            descriptor["error"] = json!("misrouting_probe_failed");
            return RunOutcome {
                descriptor,
                metrics_doc: None,
                exit_code: 4,
            };
        }
    }
    if is_l3 {
        let late = run_late_callback_probe_with_tls(execution, &tls_ctx).await;
        l3_chain = json!({
            "services": execution["chain"]["services"],
            "environment_diffs": execution["chain"].get("environment_diffs").cloned().unwrap_or_else(|| json!([])),
            "late_callback_probe": late,
            "trace_collection": {"attempted": false, "passed": false, "status": Value::Null, "trace_count": 0, "error": Value::Null},
            "traces": [],
        });
        descriptor["l3_chain"] = l3_chain.clone();
        if late["attempted"].as_bool() == Some(true) && late["passed"].as_bool() != Some(true) {
            descriptor["status"] = json!("failed");
            descriptor["reason"] = json!("late_callback_probe_failed");
            descriptor["error"] = json!("late_callback_probe_failed");
            return RunOutcome {
                descriptor,
                metrics_doc: None,
                exit_code: 4,
            };
        }
    }

    // Native async constant-arrival-rate execution
    let load = &execution["load"];
    let rate = load["iterations_per_second"].as_u64().unwrap_or(1).max(1);
    let dur_secs = load["duration_seconds"].as_u64().unwrap_or(1).max(1);
    let total_iters = load["iterations"].as_u64().unwrap_or(rate * dur_secs);
    let max_conc = load["max_concurrency"].as_u64().unwrap_or(1).max(1) as usize;
    let drain_secs = if is_l2 {
        load["drain_timeout_seconds"].as_u64().unwrap_or(30)
    } else {
        15
    };
    let selection = execution
        .get("selection")
        .and_then(|v| v.as_str())
        .unwrap_or("sequence");
    let steps = execution["steps"].as_array().cloned().unwrap_or_default();
    let weights: Vec<u64> = steps
        .iter()
        .map(|s| s.get("weight").and_then(|v| v.as_u64()).unwrap_or(1))
        .collect();
    let schedule = if selection == "weighted" {
        smooth_weighted_schedule(&weights, 200)
    } else {
        None
    };
    let mut cumulative = Vec::with_capacity(weights.len());
    let mut w_sum = 0_u64;
    for w in &weights {
        w_sum += *w;
        cumulative.push(w_sum);
    }

    let marker_header = if is_l2 {
        Some(
            execution["isolation"]["marker_header"]
                .as_str()
                .unwrap_or("X-LoadCompass-Run")
                .to_string(),
        )
    } else {
        None
    };
    let corr_header = if is_l3 {
        Some(
            execution["chain"]["correlation_header"]
                .as_str()
                .unwrap_or("X-LoadCompass-Trace")
                .to_string(),
        )
    } else {
        None
    };

    let exec_arc = Arc::new(execution.clone());
    let run_id_arc = Arc::new(run_id.to_string());
    let marker_arc = Arc::new(marker_header);
    let corr_arc = Arc::new(corr_header);
    let pool_opt = if policy.keep_alive {
        Some(HttpConnPool::with_tls(
            max_conc.clamp(8, 512),
            Duration::from_secs(60),
            tls_ctx.clone(),
        ))
    } else {
        None
    };

    let warmup_enabled = policy.warmup || load["warmup"].as_bool().unwrap_or(false);
    if warmup_enabled {
        let has_phases = execution
            .get("phases")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty());
        if policy.shard.is_some() || has_phases {
            descriptor["status"] = json!("failed");
            descriptor["reason"] = json!("warmup_unsupported_mode");
            descriptor["error"] =
                json!("warmup cannot be combined with --shard or stateful phases");
            return RunOutcome {
                descriptor,
                metrics_doc: None,
                exit_code: 2,
            };
        }
        let wu = run_auto_warmup(
            execution,
            &exec_arc,
            &run_id_arc,
            &steps,
            selection,
            &schedule,
            &cumulative,
            w_sum,
            rate,
            dur_secs,
            max_conc,
            is_l2,
            &marker_arc,
            &corr_arc,
            pool_opt.as_ref(),
            &tls_ctx,
            policy,
        )
        .await;
        descriptor["warmup"] = json!({
            "enabled": true,
            "converged": wu.converged,
            "actual_seconds": (wu.actual_seconds * 100.0).round() / 100.0,
            "max_seconds": wu.max_seconds,
            "warmup_requests": wu.warmup_requests,
            "reason": wu.reason,
        });
        if let Some(abort_reason) = wu.aborted_reason {
            descriptor["status"] = json!("stopped");
            descriptor["reason"] = json!(abort_reason);
            return RunOutcome {
                descriptor,
                metrics_doc: None,
                exit_code: 5,
            };
        }
    }

    let started_wall = unix_secs_f64();
    let started_mono = Instant::now();
    let agg = Arc::new(Mutex::new(AggState::new(started_mono)));
    let sem = Arc::new(Semaphore::new(max_conc));
    let active_vus = Arc::new(AtomicUsize::new(0));
    let (stop_tx, mut stop_rx) = watch::channel::<Option<&'static str>>(None);
    let stop_flag = Arc::new(AtomicBool::new(false));

    // Spawn independent guard + headroom sampler + optional live stderr progress task
    let guard_agg = Arc::clone(&agg);
    let guard_policy = policy.clone();
    let guard_stop_tx = stop_tx.clone();
    let guard_stop_flag = Arc::clone(&stop_flag);
    let guard_active_vus = Arc::clone(&active_vus);
    let guard_dur_secs = dur_secs;
    let guard_handle = tokio::spawn(async move {
        let mut sampler = HeadroomSampler::new();
        let mut last_hr_ts: Option<i64> = None;
        let mut last_srv_poll: Option<Instant> = None;
        let mut last_prog_print: Option<Instant> = None;
        let poll_dur = Duration::from_secs_f64(guard_policy.poll_interval.clamp(0.05, 5.0));
        let mut ticker = tokio::time::interval(poll_dur);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if guard_stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let ts = unix_secs_i64();
                    if last_hr_ts != Some(ts) {
                        last_hr_ts = Some(ts);
                        if let Some((src, sample)) = sampler.sample(ts) {
                            let mut st = guard_agg.lock().unwrap();
                            st.headroom_source = src;
                            st.headroom_samples.insert(ts, sample);
                        }
                    }
                    if let Some(ref sf) = guard_policy.stop_file {
                        if sf.exists() {
                            let _ = guard_stop_tx.send(Some("stop_file"));
                            break;
                        }
                    }
                    if let Some(ref sg) = guard_policy.server_guard {
                        let srv_interval = Duration::from_secs_f64(
                            sg.poll_interval_seconds.clamp(0.15, 15.0),
                        );
                        let due = last_srv_poll
                            .map(|t| t.elapsed() >= srv_interval)
                            .unwrap_or(true);
                        if due {
                            last_srv_poll = Some(Instant::now());
                            if let Some(sample) = poll_server_telemetry(&sg.source).await {
                                {
                                    let mut st = guard_agg.lock().unwrap();
                                    st.server_telemetry_samples.push(sample.clone());
                                }
                                if let (Some(max_host), Some(obs)) =
                                    (sg.max_host_cpu_ratio, sample.host_cpu_ratio)
                                {
                                    if obs >= max_host {
                                        let _ = guard_stop_tx.send(Some("host_cpu_guard"));
                                        break;
                                    }
                                }
                                if let (Some(max_mem), Some(obs)) =
                                    (sg.max_pod_memory_ratio, sample.pod_memory_ratio)
                                {
                                    if obs >= max_mem {
                                        let _ = guard_stop_tx.send(Some("pod_memory_guard"));
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    if guard_policy.show_progress {
                        let prog_due = last_prog_print
                            .map(|t| t.elapsed() >= Duration::from_millis(500))
                            .unwrap_or(true);
                        if prog_due {
                            last_prog_print = Some(Instant::now());
                            let line = {
                                let st = guard_agg.lock().unwrap();
                                st.progress_line(
                                    guard_dur_secs,
                                    guard_active_vus.load(Ordering::Relaxed),
                                )
                            };
                            let mut err = std::io::stderr().lock();
                            let _ = write!(err, "\r\x1b[2K{line}");
                            let _ = err.flush();
                        }
                    }
                    let breach = {
                        let st = guard_agg.lock().unwrap();
                        if let Some(reason) = st.check_guards(&guard_policy) {
                            Some(reason)
                        } else if let Some(max_stale) = guard_policy.max_stale_seconds {
                            if st.last_http_event.elapsed().as_secs_f64() >= max_stale {
                                Some("metrics_stale")
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };
                    if let Some(reason) = breach {
                        let _ = guard_stop_tx.send(Some(reason));
                        break;
                    }
                }
                _ = tokio::signal::ctrl_c() => {
                    let _ = guard_stop_tx.send(Some("user_cancelled"));
                    break;
                }
            }
        }
    });

    // Arrival-rate scheduler (supports classic single-stream, concurrent `workloads`, and stateful `phases`)
    let mut stop_reason: Option<&'static str> = None;
    let drained_cleanly: bool;

    if let Some(workloads_arr) = execution
        .get("workloads")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
    {
        let shard_spec = policy.shard;
        let mut wl_drivers: JoinSet<Option<&'static str>> = JoinSet::new();
        for wl in workloads_arr {
            let wname = wl["name"].as_str().unwrap_or("workload").to_string();
            let raw_w_rate = wl["iterations_per_second"].as_u64().unwrap_or(1);
            if raw_w_rate == 0 {
                continue;
            }
            let w_rate = raw_w_rate.max(1);
            let w_dur = wl["duration_seconds"].as_u64().unwrap_or(dur_secs).max(1);
            let w_iters = w_rate.saturating_mul(w_dur);
            let w_conc = wl["max_concurrency"]
                .as_u64()
                .map(|c| c as usize)
                .unwrap_or(max_conc)
                .max(1);
            let w_sel = wl
                .get("selection")
                .and_then(|v| v.as_str())
                .unwrap_or("sequence");
            let w_weighted = w_sel == "weighted";
            let w_steps = wl["steps"].as_array().cloned().unwrap_or_default();
            let w_weights: Vec<u64> = w_steps
                .iter()
                .map(|s| s.get("weight").and_then(|v| v.as_u64()).unwrap_or(1))
                .collect();
            let w_sched = if w_weighted {
                smooth_weighted_schedule(&w_weights, 200)
            } else {
                None
            };
            let mut w_cum = Vec::with_capacity(w_weights.len());
            let mut w_wsum = 0_u64;
            for w in &w_weights {
                w_wsum += *w;
                w_cum.push(w_wsum);
            }
            {
                let mut st = agg.lock().unwrap();
                st.record_workload_planned(&wname, w_iters);
            }
            let mut wl_exec = execution.clone();
            if let Some(wh) = wl.get("headers_from_env").and_then(|v| v.as_object()) {
                let mut merged = wl_exec
                    .get("headers_from_env")
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();
                for (k, v) in wh {
                    merged.insert(k.clone(), v.clone());
                }
                wl_exec["headers_from_env"] = Value::Object(merged);
            }
            let wl_exec_arc = Arc::new(wl_exec);
            let rid = Arc::clone(&run_id_arc);
            let mh = Arc::clone(&marker_arc);
            let ch = Arc::clone(&corr_arc);
            let ag = Arc::clone(&agg);
            let av = Arc::clone(&active_vus);
            let p_opt = pool_opt.clone();
            let wl_tls = tls_ctx.clone();
            let trace_w3c = policy.trace_w3c;
            let mut local_stop_rx = stop_rx.clone();
            let w_steps_arc = Arc::new(w_steps);
            let w_sched_arc = Arc::new(w_sched);
            let w_cum_arc = Arc::new(w_cum);
            let wname_arc = Arc::new(wname);

            wl_drivers.spawn(async move {
                let w_sem = Arc::new(Semaphore::new(w_conc));
                let mut local_join: JoinSet<()> = JoinSet::new();
                let tick_ns = 1_000_000_000_u64 / w_rate;
                let mut interval = tokio::time::interval(Duration::from_nanos(tick_ns.max(1)));
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Burst);
                let mut local_reason: Option<&'static str> = None;

                for local_iter in 0..w_iters {
                    let iter = global_iter_index(local_iter, shard_spec);
                    tokio::select! {
                        biased;
                        _ = local_stop_rx.changed() => {
                            local_reason = *local_stop_rx.borrow();
                            break;
                        }
                        _ = interval.tick() => {
                            if let Some(r) = *local_stop_rx.borrow() {
                                local_reason = Some(r);
                                break;
                            }
                            match Arc::clone(&w_sem).try_acquire_owned() {
                                Ok(permit) => {
                                    let vu_now = av.fetch_add(1, Ordering::SeqCst) + 1;
                                    let ts = unix_secs_i64();
                                    {
                                        let mut st = ag.lock().unwrap();
                                        st.record_vu(ts, vu_now);
                                    }
                                    let ex = Arc::clone(&wl_exec_arc);
                                    let rid_c = Arc::clone(&rid);
                                    let stps = Arc::clone(&w_steps_arc);
                                    let sch = Arc::clone(&w_sched_arc);
                                    let cum = Arc::clone(&w_cum_arc);
                                    let mh_c = Arc::clone(&mh);
                                    let ch_c = Arc::clone(&ch);
                                    let ag_c = Arc::clone(&ag);
                                    let av_c = Arc::clone(&av);
                                    let task_pool = p_opt.clone();
                                    let task_tls = wl_tls.clone();
                                    let wn = Arc::clone(&wname_arc);
                                    local_join.spawn(async move {
                                        let trace_id = format!("{}-{}-{iter}", rid_c.as_str(), wn.as_str());
                                        let mut extracted = HashMap::new();
                                        let iter_ok = if w_weighted {
                                            let idx = pick_weighted_step(iter, &sch, &cum, w_wsum);
                                            execute_step(
                                                &ex, &stps[idx], &rid_c, iter, vu_now, &trace_id,
                                                &mut extracted, &ag_c, is_l2, mh_c.as_deref(), ch_c.as_deref(),
                                                task_pool.as_ref(), &task_tls, trace_w3c, Some(wn.as_str()), None,
                                            ).await
                                        } else {
                                            let mut all_ok = true;
                                            for step in stps.iter() {
                                                let ok = execute_step(
                                                    &ex, step, &rid_c, iter, vu_now, &trace_id,
                                                    &mut extracted, &ag_c, is_l2, mh_c.as_deref(), ch_c.as_deref(),
                                                    task_pool.as_ref(), &task_tls, trace_w3c, Some(wn.as_str()), None,
                                                ).await;
                                                if !ok {
                                                    all_ok = false;
                                                }
                                            }
                                            all_ok
                                        };
                                        let end_ts = unix_secs_i64();
                                        {
                                            let mut st = ag_c.lock().unwrap();
                                            st.record_iteration(end_ts, iter_ok);
                                            st.record_workload_iter(wn.as_str());
                                        }
                                        av_c.fetch_sub(1, Ordering::SeqCst);
                                        drop(permit);
                                    });
                                }
                                Err(_) => {
                                    let ts = unix_secs_i64();
                                    let mut st = ag.lock().unwrap();
                                    st.record_vu(ts, av.load(Ordering::SeqCst).max(w_conc));
                                    st.record_dropped(ts);
                                    st.record_workload_dropped(wname_arc.as_str());
                                }
                            }
                        }
                    }
                }
                if local_reason.is_some() && !is_l2 {
                    local_join.abort_all();
                    while local_join.join_next().await.is_some() {}
                } else {
                    let _ = tokio::time::timeout(Duration::from_secs(drain_secs), async {
                        while local_join.join_next().await.is_some() {}
                    })
                    .await;
                    local_join.abort_all();
                    while local_join.join_next().await.is_some() {}
                }
                local_reason
            });
        }
        let drain_res =
            tokio::time::timeout(Duration::from_secs(dur_secs + drain_secs + 30), async {
                while let Some(res) = wl_drivers.join_next().await {
                    if let Ok(Some(r)) = res {
                        if stop_reason.is_none() {
                            stop_reason = Some(r);
                        }
                    }
                }
            })
            .await;
        if drain_res.is_err() {
            wl_drivers.abort_all();
            while wl_drivers.join_next().await.is_some() {}
            drained_cleanly = false;
        } else {
            drained_cleanly = true;
        }
    } else if let Some(phases_arr) = execution
        .get("phases")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
    {
        let mut pools: HashMap<String, Vec<String>> = HashMap::new();
        let mut all_drained = true;

        for ph in phases_arr {
            if let Some(r) = *stop_rx.borrow() {
                stop_reason = Some(r);
                break;
            }
            let pname = ph["name"].as_str().unwrap_or("phase").to_string();
            let p_rate = ph["iterations_per_second"].as_u64().unwrap_or(rate).max(1);
            let p_dur = ph["duration_seconds"].as_u64().unwrap_or(dur_secs).max(1);
            let p_conc = ph["max_concurrency"]
                .as_u64()
                .map(|c| c as usize)
                .unwrap_or(max_conc)
                .max(1);
            let p_sel = ph
                .get("selection")
                .and_then(|v| v.as_str())
                .unwrap_or("sequence");
            let p_weighted = p_sel == "weighted";
            let p_steps = ph["steps"].as_array().cloned().unwrap_or_default();
            let p_weights: Vec<u64> = p_steps
                .iter()
                .map(|s| s.get("weight").and_then(|v| v.as_u64()).unwrap_or(1))
                .collect();
            let p_sched = if p_weighted {
                smooth_weighted_schedule(&p_weights, 200)
            } else {
                None
            };
            let mut p_cum = Vec::with_capacity(p_weights.len());
            let mut p_wsum = 0_u64;
            for w in &p_weights {
                p_wsum += *w;
                p_cum.push(p_wsum);
            }

            let from_pool_name = ph
                .get("from_pool")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let pool_items: Vec<String> = match &from_pool_name {
                Some(fp) => {
                    let mut items = pools.get(fp).cloned().unwrap_or_default();
                    if let Some(limit) = ph.get("count").and_then(|v| v.as_u64()) {
                        items.truncate(limit as usize);
                    }
                    items
                }
                None => Vec::new(),
            };
            let consumed_count = pool_items.len() as u64;
            let p_iters = if from_pool_name.is_some() {
                consumed_count
            } else if let Some(c) = ph.get("count").and_then(|v| v.as_u64()) {
                c
            } else {
                p_rate.saturating_mul(p_dur)
            };

            let export_spec = ph
                .get("export_pool")
                .and_then(|v| v.as_object())
                .and_then(|m| {
                    Some((
                        m.get("pool")?.as_str()?.to_string(),
                        m.get("from_extract")?.as_str()?.to_string(),
                    ))
                });
            let exported_buf: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

            let mut ph_exec = execution.clone();
            if let Some(ph_h) = ph.get("headers_from_env").and_then(|v| v.as_object()) {
                let mut merged = ph_exec
                    .get("headers_from_env")
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();
                for (k, v) in ph_h {
                    merged.insert(k.clone(), v.clone());
                }
                ph_exec["headers_from_env"] = Value::Object(merged);
            }
            let ph_exec_arc = Arc::new(ph_exec);
            let p_steps_arc = Arc::new(p_steps);
            let p_sched_arc = Arc::new(p_sched);
            let p_cum_arc = Arc::new(p_cum);
            let pname_arc = Arc::new(pname.clone());
            let p_sem = Arc::new(Semaphore::new(p_conc));
            let mut ph_join: JoinSet<()> = JoinSet::new();
            let ph_started = Instant::now();

            let tick_ns = 1_000_000_000_u64 / p_rate;
            let mut interval = tokio::time::interval(Duration::from_nanos(tick_ns.max(1)));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Burst);

            for local_iter in 0..p_iters {
                let iter = global_iter_index(local_iter, policy.shard);
                tokio::select! {
                    biased;
                    _ = stop_rx.changed() => {
                        stop_reason = *stop_rx.borrow();
                        break;
                    }
                    _ = interval.tick() => {
                        if let Some(r) = *stop_rx.borrow() {
                            stop_reason = Some(r);
                            break;
                        }
                        let pool_item = if let Some(ref fp) = from_pool_name {
                            pool_items.get(local_iter as usize).map(|v| (fp.clone(), v.clone()))
                        } else {
                            None
                        };
                        match Arc::clone(&p_sem).try_acquire_owned() {
                            Ok(permit) => {
                                let vu_now = active_vus.fetch_add(1, Ordering::SeqCst) + 1;
                                let ts = unix_secs_i64();
                                {
                                    let mut st = agg.lock().unwrap();
                                    st.record_vu(ts, vu_now);
                                }
                                let ex = Arc::clone(&ph_exec_arc);
                                let rid = Arc::clone(&run_id_arc);
                                let stps = Arc::clone(&p_steps_arc);
                                let sch = Arc::clone(&p_sched_arc);
                                let cum = Arc::clone(&p_cum_arc);
                                let mh = Arc::clone(&marker_arc);
                                let ch = Arc::clone(&corr_arc);
                                let ag = Arc::clone(&agg);
                                let av = Arc::clone(&active_vus);
                                let task_pool = pool_opt.clone();
                                let task_tls = tls_ctx.clone();
                                let trace_w3c = policy.trace_w3c;
                                let pn = Arc::clone(&pname_arc);
                                let exp_key = export_spec.as_ref().map(|(_, k)| k.clone());
                                let exp_buf = Arc::clone(&exported_buf);

                                ph_join.spawn(async move {
                                    let trace_id = format!("{}-{}-{iter}", rid.as_str(), pn.as_str());
                                    let mut extracted = HashMap::new();
                                    if let Some((fp, val)) = pool_item {
                                        extracted.insert(format!("pool.{fp}"), val);
                                    }
                                    let iter_ok = if p_weighted {
                                        let idx = pick_weighted_step(iter, &sch, &cum, p_wsum);
                                        execute_step(
                                            &ex, &stps[idx], &rid, iter, vu_now, &trace_id,
                                            &mut extracted, &ag, is_l2, mh.as_deref(), ch.as_deref(),
                                            task_pool.as_ref(), &task_tls, trace_w3c, None, Some(pn.as_str()),
                                        ).await
                                    } else {
                                        let mut all_ok = true;
                                        for step in stps.iter() {
                                            let ok = execute_step(
                                                &ex, step, &rid, iter, vu_now, &trace_id,
                                                &mut extracted, &ag, is_l2, mh.as_deref(), ch.as_deref(),
                                                task_pool.as_ref(), &task_tls, trace_w3c, None, Some(pn.as_str()),
                                            ).await;
                                            if !ok {
                                                all_ok = false;
                                            }
                                        }
                                        all_ok
                                    };
                                    if iter_ok {
                                        if let Some(ref ek) = exp_key {
                                            if let Some(val) = extracted.get(ek) {
                                                exp_buf.lock().unwrap().push(val.clone());
                                            }
                                        }
                                    }
                                    let end_ts = unix_secs_i64();
                                    {
                                        let mut st = ag.lock().unwrap();
                                        st.record_iteration(end_ts, iter_ok);
                                        st.record_phase_iter(pn.as_str());
                                    }
                                    av.fetch_sub(1, Ordering::SeqCst);
                                    drop(permit);
                                });
                            }
                            Err(_) => {
                                let ts = unix_secs_i64();
                                let mut st = agg.lock().unwrap();
                                st.record_vu(ts, p_conc);
                                st.record_dropped(ts);
                                st.record_phase_dropped(pname_arc.as_str());
                            }
                        }
                    }
                }
            }

            let ph_drain = tokio::time::timeout(Duration::from_secs(drain_secs), async {
                while ph_join.join_next().await.is_some() {}
            })
            .await;
            if ph_drain.is_err() {
                ph_join.abort_all();
                while ph_join.join_next().await.is_some() {}
                all_drained = false;
            }
            let exported_count = if let Some((pool_name, _)) = export_spec {
                let items = exported_buf.lock().unwrap().clone();
                let n = items.len() as u64;
                pools.insert(pool_name, items);
                n
            } else {
                0
            };
            {
                let mut st = agg.lock().unwrap();
                st.record_phase_meta(
                    &pname,
                    p_iters,
                    consumed_count,
                    exported_count,
                    ph_started.elapsed().as_secs_f64(),
                );
            }
            if stop_reason.is_some() || !all_drained {
                break;
            }
        }
        drained_cleanly = all_drained;
    } else {
        let mut join_set: JoinSet<()> = JoinSet::new();
        let steps_arc = Arc::new(steps);
        let schedule_arc = Arc::new(schedule);
        let cum_arc = Arc::new(cumulative);
        let weighted = selection == "weighted";

        let tick_ns = 1_000_000_000_u64 / rate;
        let mut interval = tokio::time::interval(Duration::from_nanos(tick_ns.max(1)));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Burst);

        for local_iter in 0..total_iters {
            let iter = global_iter_index(local_iter, policy.shard);
            tokio::select! {
                biased;
                _ = stop_rx.changed() => {
                    stop_reason = *stop_rx.borrow();
                    break;
                }
                _ = interval.tick() => {
                    if let Some(r) = *stop_rx.borrow() {
                        stop_reason = Some(r);
                        break;
                    }
                    if started_mono.elapsed().as_secs() > dur_secs && local_iter >= total_iters {
                        break;
                    }
                    match Arc::clone(&sem).try_acquire_owned() {
                        Ok(permit) => {
                            let vu_now = active_vus.fetch_add(1, Ordering::SeqCst) + 1;
                            let ts = unix_secs_i64();
                            {
                                let mut st = agg.lock().unwrap();
                                st.record_vu(ts, vu_now);
                            }
                            let ex = Arc::clone(&exec_arc);
                            let rid = Arc::clone(&run_id_arc);
                            let stps = Arc::clone(&steps_arc);
                            let sch = Arc::clone(&schedule_arc);
                            let cum = Arc::clone(&cum_arc);
                            let mh = Arc::clone(&marker_arc);
                            let ch = Arc::clone(&corr_arc);
                            let ag = Arc::clone(&agg);
                            let av = Arc::clone(&active_vus);
                            let task_pool = pool_opt.clone();
                            let task_tls = tls_ctx.clone();
                            let trace_w3c = policy.trace_w3c;
                            join_set.spawn(async move {
                                let trace_id = format!("{}-{iter}", rid.as_str());
                                let mut extracted = HashMap::new();
                                let iter_ok = if weighted {
                                    let idx = pick_weighted_step(iter, &sch, &cum, w_sum);
                                    execute_step(
                                        &ex, &stps[idx], &rid, iter, vu_now, &trace_id,
                                        &mut extracted, &ag, is_l2, mh.as_deref(), ch.as_deref(),
                                        task_pool.as_ref(), &task_tls, trace_w3c, None, None,
                                    ).await
                                } else {
                                    let mut all_ok = true;
                                    for step in stps.iter() {
                                        let ok = execute_step(
                                            &ex, step, &rid, iter, vu_now, &trace_id,
                                            &mut extracted, &ag, is_l2, mh.as_deref(), ch.as_deref(),
                                            task_pool.as_ref(), &task_tls, trace_w3c, None, None,
                                        ).await;
                                        if !ok {
                                            all_ok = false;
                                        }
                                    }
                                    all_ok
                                };
                                let end_ts = unix_secs_i64();
                                {
                                    let mut st = ag.lock().unwrap();
                                    st.record_iteration(end_ts, iter_ok);
                                }
                                av.fetch_sub(1, Ordering::SeqCst);
                                drop(permit);
                            });
                        }
                        Err(_) => {
                            let ts = unix_secs_i64();
                            let mut st = agg.lock().unwrap();
                            st.record_vu(ts, max_conc);
                            st.record_dropped(ts);
                        }
                    }
                }
            }
        }

        // Drain in-flight tasks (or abort immediately on hard guard stop for L1)
        drained_cleanly = if stop_reason.is_some() && !is_l2 {
            join_set.abort_all();
            while join_set.join_next().await.is_some() {}
            true
        } else {
            let drain_res = tokio::time::timeout(Duration::from_secs(drain_secs), async {
                while join_set.join_next().await.is_some() {}
            })
            .await;
            if drain_res.is_err() {
                join_set.abort_all();
                while join_set.join_next().await.is_some() {}
                false
            } else {
                true
            }
        };
    }

    stop_flag.store(true, Ordering::Relaxed);
    guard_handle.abort();
    let _ = guard_handle.await;
    if policy.show_progress {
        let mut err = std::io::stderr().lock();
        let _ = write!(err, "\r\x1b[2K");
        let _ = err.flush();
    }

    let ended_wall = unix_secs_f64();
    let actual_dur = (started_mono.elapsed().as_secs_f64() * 1000.0).round() / 1000.0;
    let started_unix = started_wall.floor() as i64;
    let ended_unix = (ended_wall.ceil() as i64).max(started_unix);
    let started_iso =
        DateTime::<Utc>::from_timestamp(started_wall as i64, ((started_wall.fract()) * 1e9) as u32)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default();
    let ended_iso =
        DateTime::<Utc>::from_timestamp(ended_wall as i64, ((ended_wall.fract()) * 1e9) as u32)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default();

    let (summary, buckets, headroom, histograms, server_telemetry) = {
        let st = agg.lock().unwrap();
        let (s, b, h, hist) = st.snapshot();
        let srv = policy
            .server_guard
            .as_ref()
            .map(|sg| st.server_telemetry_summary(&sg.source));
        (s, b, h, hist, srv)
    };
    if let Some(srv_doc) = server_telemetry {
        descriptor["server_telemetry"] = srv_doc;
    }

    // L3 trace collection (after drain, before cleanup!)
    if is_l3 {
        let collected = collect_chain_traces_with_tls(execution, run_id, &tls_ctx).await;
        let mut tc = collected.clone();
        if let Some(m) = tc.as_object_mut() {
            m.remove("traces");
        }
        l3_chain["trace_collection"] = tc;
        l3_chain["traces"] = collected["traces"].clone();
        descriptor["l3_chain"] = l3_chain;
    }

    // L2/L3 post-run cleanup & residue verification (always runs!)
    if is_l2 {
        let sub_ok = summary["l2_metrics"]["submit_ok"].as_u64().unwrap_or(0);
        let term_tot = summary["l2_metrics"]["terminal_ok"].as_u64().unwrap_or(0)
            + summary["l2_metrics"]["terminal_failed"]
                .as_u64()
                .unwrap_or(0);
        l2_lifecycle["drain"] = json!({
            "drain_timeout_seconds": drain_secs,
            "drained_cleanly": drained_cleanly && term_tot >= sub_ok,
        });
        l2_lifecycle["cleanup"] = run_cleanup_with_tls(execution, run_id, &tls_ctx).await;
        l2_lifecycle["residue_check"] =
            run_residue_check_with_tls(execution, run_id, &tls_ctx).await;
        descriptor["l2_lifecycle"] = l2_lifecycle;
    }

    let biz_ok_all = summary["business_failed_requests"].as_u64().unwrap_or(0) == 0
        && summary["business_failed_iterations"].as_u64().unwrap_or(0) == 0;
    let term_ok_all = summary
        .get("l2_metrics")
        .and_then(|m| m.get("terminal_failed"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        == 0;
    let (status, reason, exit_code) = if let Some(r) = stop_reason {
        ("stopped", r, 5_u8)
    } else if !drained_cleanly {
        ("timeout", "timeout", 4_u8)
    } else if biz_ok_all && term_ok_all {
        ("passed", "process_exit", 0_u8)
    } else {
        ("failed", "process_exit", 4_u8)
    };

    descriptor["status"] = json!(status);
    descriptor["reason"] = json!(reason);
    descriptor["exit_code"] = json!(if exit_code == 0 { 0 } else { 99 });
    descriptor["window"] = json!({
        "started_at": started_iso,
        "ended_at": ended_iso,
        "started_unix": started_unix,
        "ended_unix": ended_unix,
        "actual_duration_seconds": actual_dur,
    });
    descriptor["metrics_file"] = json!("metrics.json");
    let mut full_summary = summary;
    full_summary["planned_iterations"] = load["iterations"].clone();
    full_summary["planned_requests"] = load["request_count"].clone();
    descriptor["summary"] = full_summary;

    let metrics_doc = json!({
        "schema": 1,
        "run": run_id,
        "bucket_seconds": 1,
        "started_unix": started_unix,
        "ended_unix": ended_unix,
        "units": {
            "latency_ms": "ms",
            "cpu_ratio": "ratio_0_1",
            "memory_ratio": "ratio_0_1",
        },
        "buckets": buckets,
        "generator_headroom": headroom,
        "histograms": histograms,
    });

    RunOutcome {
        descriptor,
        metrics_doc: Some(metrics_doc),
        exit_code,
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_async_fairness, AsyncTaskSample};

    #[test]
    fn async_fairness_clears_healthy_and_fair_fifo_overload() {
        // 1. Healthy FIFO: every task finishes in ~4s in submission order.
        let healthy: Vec<AsyncTaskSample> = (0..30)
            .map(|i| {
                let submit = i as f64 * 500.0;
                let dur = 4000.0 + (i % 3) as f64 * 100.0;
                AsyncTaskSample {
                    step: "create-job".into(),
                    submit_ms: submit,
                    finish_ms: submit + dur,
                    duration_ms: dur,
                    ok: true,
                    timed_out: false,
                }
            })
            .collect();
        let hf = compute_async_fairness(&healthy).expect("fairness computed");
        assert_eq!(hf["starvation_suspected"], false);
        assert_eq!(hf["overtaken_timed_out"], 0);
        assert_eq!(hf["ok_overtake_ratio"], 0.0);

        // 2. Fair FIFO overload: early tasks succeed while late tasks queue past 30s timeout.
        let fair_overload: Vec<AsyncTaskSample> = (0..30)
            .map(|i| {
                let submit = i as f64 * 500.0;
                let ok = i < 18;
                let dur = if ok {
                    6000.0 + i as f64 * 1000.0
                } else {
                    30_000.0
                };
                AsyncTaskSample {
                    step: "create-job".into(),
                    submit_ms: submit,
                    finish_ms: submit + dur,
                    duration_ms: dur,
                    ok,
                    timed_out: !ok,
                }
            })
            .collect();
        let fof = compute_async_fairness(&fair_overload).expect("fairness computed");
        assert_eq!(fof["starvation_suspected"], false);
        assert_eq!(fof["overtaken_timed_out"], 0);
        assert!(fof["late_half_timeout_rate"].as_f64().unwrap() > 0.5);
        assert!(fof["early_half_timeout_rate"].as_f64().unwrap() < 0.1);
    }

    #[test]
    fn async_fairness_detects_starvation_when_later_tasks_overtake_early_timeouts() {
        // Simulated unfair queue (e.g. biased key scan): even indices finish in 9s,
        // odd indices starve until the 30s timeout even when submitted early.
        let starved: Vec<AsyncTaskSample> = (0..40)
            .map(|i| {
                let submit = i as f64 * 500.0;
                let ok = i % 2 == 0;
                let dur = if ok { 9000.0 } else { 30_000.0 };
                AsyncTaskSample {
                    step: "create-job".into(),
                    submit_ms: submit,
                    finish_ms: submit + dur,
                    duration_ms: dur,
                    ok,
                    timed_out: !ok,
                }
            })
            .collect();
        let sf = compute_async_fairness(&starved).expect("fairness computed");
        assert_eq!(sf["starvation_suspected"], true);
        assert!(sf["overtaken_timed_out"].as_u64().unwrap() >= 10);
        assert!(sf["timed_out_overtaken_ratio"].as_f64().unwrap() >= 0.8);
    }

    #[test]
    fn slow_traces_includes_slowest_and_timed_out_l2_async_completions() {
        let mut agg = super::AggState::new(super::Instant::now());
        // Record 15 fast-POST iterations where the 1st had a fast POST (50ms) but timed out
        // asynchronously at 30_000ms, while iterations 2..15 had slower POSTs (500ms) and fast 2s completions.
        for i in 0..15 {
            let tid = format!("{:032x}", i + 1);
            let resp = super::HttpResponse {
                status: Some(202),
                grpc_status: None,
                grpc_message: None,
                body: Vec::new(),
                error: None,
                blocked_ms: 0.0,
                connecting_ms: 0.0,
                tls_ms: 0.0,
                sending_ms: 0.1,
                waiting_ms: if i == 0 { 49.0 } else { 499.0 },
                receiving_ms: 0.9,
                duration_ms: if i == 0 { 50.0 } else { 500.0 },
            };
            agg.record_http_request(
                1000 + i,
                "create-env",
                "POST",
                &resp,
                Some(true),
                Some(&tid),
                None,
                None,
            );
            let (term_ok, timed_out, comp_ms) = if i == 0 {
                (false, true, 30_000.0)
            } else {
                (true, false, 2000.0 + i as f64 * 100.0)
            };
            agg.record_l2_async_terminal(
                "create-env",
                true,
                i as f64 * 100.0,
                term_ok,
                timed_out,
                comp_ms,
            );
            agg.record_l2_async_trace(
                1000 + i,
                "create-env",
                "POST",
                &resp,
                true,
                term_ok,
                timed_out,
                comp_ms,
                Some(&tid),
            );
        }
        let (summary, _, _, _) = agg.snapshot();
        let traces = summary["slow_traces"]
            .as_array()
            .expect("slow_traces array");
        assert!(!traces.is_empty());
        // The timed-out async workflow must be ranked first even though its POST was the fastest (50ms).
        assert_eq!(traces[0]["trace_id"], format!("{:032x}", 1));
        assert_eq!(traces[0]["timed_out"], true);
        assert_eq!(traces[0]["terminal_ok"], false);
        assert_eq!(traces[0]["completion_ms"], 30_000.0);
        // No duplicate trace IDs after merging async and HTTP slow traces.
        let unique: std::collections::HashSet<&str> = traces
            .iter()
            .filter_map(|v| v["trace_id"].as_str())
            .collect();
        assert_eq!(unique.len(), traces.len());
    }

    #[test]
    fn progress_line_formats_rps_latency_and_server_telemetry() {
        use super::{AggState, HttpResponse, ServerTelemetrySample};
        let mut agg = AggState::new(std::time::Instant::now());
        let resp = HttpResponse {
            status: Some(200),
            grpc_status: None,
            grpc_message: None,
            body: Vec::new(),
            blocked_ms: 0.0,
            connecting_ms: 0.0,
            tls_ms: 0.0,
            sending_ms: 0.0,
            waiting_ms: 12.0,
            receiving_ms: 1.0,
            duration_ms: 13.5,
            error: None,
        };
        agg.record_http_request(1000, "probe", "GET", &resp, Some(true), None, None, None);
        agg.server_telemetry_samples.push(ServerTelemetrySample {
            ts: 1000,
            host_cpu_ratio: Some(0.62),
            pod_memory_ratio: Some(0.48),
            ..Default::default()
        });
        let line = agg.progress_line(30, 5);
        assert!(line.contains("[lc]"));
        assert!(line.contains("P95  13.5ms"));
        assert!(line.contains("host 62% mem 48%"));
    }

    #[test]
    fn remote_sharded_plan_validates_per_shard_slice_against_remote_cap() {
        let dir = std::env::temp_dir().join(format!(
            "lc-shard-remote-cap-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = serde_json::json!({
            "schema": 1,
            "target": {"service": "api", "environment": "staging-lab", "revision": "v1"},
            "load": {
                "iterations_per_second": 120,
                "duration_seconds": 60,
                "max_total_requests": 12000,
                "max_concurrency": 120,
                "retries": 0,
                "redirects": 0
            },
            "scenarios": [{
                "name": "read-heavy",
                "steps": [{
                    "name": "get-items",
                    "method": "GET",
                    "path": "/items",
                    "effect": "read",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "body_non_empty", "equals": true}
                    ]
                }]
            }]
        });
        let reviewed = crate::planning::review_plan(&spec).unwrap();
        assert_eq!(reviewed["status"], "ready");
        let plan_path = dir.join("plan.json");
        std::fs::write(&plan_path, serde_json::to_string_pretty(&reviewed).unwrap()).unwrap();

        // Unsharded remote run at 120 rps exceeds REMOTE_MAX_RATE (50).
        assert!(super::load_execution_plan_for_shard(
            &plan_path,
            "read-heavy",
            "https://staging.example.test",
            Some("staging.example.test"),
            None,
        )
        .is_err());

        // 3 shards -> 40 rps / 40 conc / 2400 reqs per shard: allowed!
        assert!(super::load_execution_plan_for_shard(
            &plan_path,
            "read-heavy",
            "https://staging.example.test",
            Some("staging.example.test"),
            Some(super::ShardSpec { index: 1, total: 3 }),
        )
        .is_ok());

        // 2 shards -> 60 rps per shard > REMOTE_MAX_RATE (50): rejected!
        assert!(super::load_execution_plan_for_shard(
            &plan_path,
            "read-heavy",
            "https://staging.example.test",
            Some("staging.example.test"),
            Some(super::ShardSpec { index: 1, total: 2 }),
        )
        .is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

fn sanitize_error_sample(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let compact = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut safe = compact;
    for marker in ["http://", "https://", "Bearer ", "bearer ", "Basic "] {
        if let Some(idx) = safe.find(marker) {
            safe.truncate(idx);
            safe.push_str("[redacted]");
        }
    }
    const MAX_LEN: usize = 160;
    if safe.chars().count() > MAX_LEN {
        let mut out: String = safe.chars().take(MAX_LEN).collect();
        out.push_str("...");
        out
    } else {
        safe
    }
}

fn classify_request_error(resp: &HttpResponse) -> Option<(String, String)> {
    if let Some(ref raw) = resp.error {
        let sample = sanitize_error_sample(raw);
        let lower = sample.to_ascii_lowercase();
        if lower.contains("noapplicationprotocol") || lower.contains("no application protocol") {
            return Some((
                "tls_alpn_mismatch".into(),
                format!("{sample} (server rejected requested ALPN protocol)"),
            ));
        }
        if lower.contains("unknownissuer")
            || lower.contains("invalidcertificate")
            || lower.contains("badsignature")
            || lower.contains("notvalidforname")
            || lower.contains("certificate verify")
            || lower.contains("unknown certificate")
            || (lower.contains("tls")
                && (lower.contains("expired") || lower.contains("notvalidyet")))
        {
            return Some((
                "tls_certificate_error".into(),
                format!(
                    "{sample} (pass --ca-cert <PEM> for internal non-prod CAs; verification is never skipped)"
                ),
            ));
        }
        if lower.contains("handshakefailure")
            || lower.contains("handshake_failure")
            || lower.contains("protocolversion")
            || lower.contains("insufficientsecurity")
            || lower.contains("unexpectedmessage")
        {
            return Some((
                "tls_handshake_failure".into(),
                format!(
                    "{sample} (server may only support legacy non-AEAD TLS 1.2 CBC ciphers or incompatible TLS/ALPN)"
                ),
            ));
        }
        let code = if lower.starts_with("timeout") {
            "timeout"
        } else if lower.starts_with("dns:") {
            "dns_error"
        } else if lower.starts_with("connect:") {
            "connect_error"
        } else if lower.starts_with("quic_") || lower.starts_with("http3_handshake:") {
            "quic_handshake_error"
        } else if lower.starts_with("http3_") {
            "http3_error"
        } else if lower.starts_with("http2_") {
            "http2_error"
        } else if lower.starts_with("tls:") {
            "tls_error"
        } else {
            "transport_error"
        };
        return Some((code.into(), sample));
    }
    if let Some(status) = resp.status {
        if status >= 400 {
            return Some((format!("http_{status}"), format!("HTTP {status}")));
        }
    }
    None
}

#[cfg(test)]
mod error_classification_tests {
    use super::*;

    fn mk_resp(status: Option<u16>, error: Option<&str>) -> HttpResponse {
        HttpResponse {
            status,
            grpc_status: None,
            grpc_message: None,
            body: Vec::new(),
            blocked_ms: 0.0,
            connecting_ms: 0.0,
            tls_ms: 0.0,
            sending_ms: 0.0,
            waiting_ms: 0.0,
            receiving_ms: 0.0,
            duration_ms: 1.0,
            error: error.map(|s| s.to_string()),
        }
    }

    #[test]
    fn classify_request_error_sanitizes_and_categorizes_tls_and_http_errors() {
        let (c1, s1) = classify_request_error(&mk_resp(
            None,
            Some("tls: received fatal alert: HandshakeFailure"),
        ))
        .unwrap();
        assert_eq!(c1, "tls_handshake_failure");
        assert!(s1.contains("CBC"));

        let (c2, s2) = classify_request_error(&mk_resp(
            None,
            Some("quic_tls: invalid peer certificate: UnknownIssuer"),
        ))
        .unwrap();
        assert_eq!(c2, "tls_certificate_error");
        assert!(s2.contains("--ca-cert"));

        let (c3, _) = classify_request_error(&mk_resp(
            None,
            Some("tls: received fatal alert: NoApplicationProtocol"),
        ))
        .unwrap();
        assert_eq!(c3, "tls_alpn_mismatch");

        let (c4, s4) = classify_request_error(&mk_resp(
            None,
            Some("connect: failed calling https://secret.example/token?a=1"),
        ))
        .unwrap();
        assert_eq!(c4, "connect_error");
        assert!(!s4.contains("secret.example"));
        assert!(s4.contains("[redacted]"));

        let (c5, s5) = classify_request_error(&mk_resp(Some(503), None)).unwrap();
        assert_eq!(c5, "http_503");
        assert_eq!(s5, "HTTP 503");

        assert!(classify_request_error(&mk_resp(Some(200), None)).is_none());
    }

    #[test]
    fn warmup_convergence_tracker_detects_steady_state_and_rejects_monotonic_drop() {
        let mut t = WarmupConvergenceTracker::new(2.0, 12.0, 4, 0.15);
        // Window 1 (cold start ~90ms): only 1 window so not converged
        assert_eq!(t.evaluate_window(2.0, &[85.0, 90.0, 92.0, 88.0]), None);
        // Window 2 (still dropping to ~40ms): >15% change -> not converged
        assert_eq!(t.evaluate_window(4.0, &[42.0, 38.0, 41.0, 39.0]), None);
        // Window 3 (settled ~18ms): still >15% drop from 40ms -> not converged
        assert_eq!(t.evaluate_window(6.0, &[18.0, 19.0, 17.5, 18.5]), None);
        // Window 4 (still ~18.5ms, flat vs window 3, though window 2 was 40ms -> monotonic check!)
        // Wait: window 2 was 40ms and window 4 is 18.5ms -> still dropped >15% over 2 steps;
        // once window 5 is also ~18.2ms, last 3 windows [18.5, 18.5, 18.2] are all flat!
        assert_eq!(t.evaluate_window(8.0, &[18.2, 18.8, 17.9, 18.4]), None);
        assert_eq!(
            t.evaluate_window(10.0, &[18.1, 18.4, 17.8, 18.3]),
            Some((true, "p95_stabilized"))
        );

        // Max cap forces transition with converged=false when latency never stabilizes
        let mut t2 = WarmupConvergenceTracker::new(2.0, 6.0, 4, 0.15);
        assert_eq!(t2.evaluate_window(2.0, &[10.0, 12.0, 11.0, 13.0]), None);
        assert_eq!(t2.evaluate_window(4.0, &[30.0, 32.0, 31.0, 35.0]), None);
        assert_eq!(
            t2.evaluate_window(6.0, &[80.0, 82.0, 81.0, 85.0]),
            Some((false, "max_warmup_reached"))
        );
    }
}

struct WarmupConvergenceTracker {
    min_warmup_secs: f64,
    max_warmup_secs: f64,
    min_samples_per_window: usize,
    rel_tolerance: f64,
    window_p95s: Vec<f64>,
}

impl WarmupConvergenceTracker {
    fn new(
        min_warmup_secs: f64,
        max_warmup_secs: f64,
        min_samples_per_window: usize,
        rel_tolerance: f64,
    ) -> Self {
        Self {
            min_warmup_secs,
            max_warmup_secs,
            min_samples_per_window,
            rel_tolerance,
            window_p95s: Vec::new(),
        }
    }

    /// Evaluate a completed warmup slice and return `Some((converged, reason))` when warmup ends.
    fn evaluate_window(
        &mut self,
        elapsed_secs: f64,
        latencies: &[f64],
    ) -> Option<(bool, &'static str)> {
        if latencies.len() >= self.min_samples_per_window {
            let mut sorted = latencies.to_vec();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let idx = ((sorted.len() as f64 * 0.95).ceil() as usize)
                .saturating_sub(1)
                .min(sorted.len() - 1);
            self.window_p95s.push(sorted[idx]);
        }

        if elapsed_secs >= self.min_warmup_secs && self.window_p95s.len() >= 2 {
            let n = self.window_p95s.len();
            let prev = self.window_p95s[n - 2];
            let curr = self.window_p95s[n - 1];
            let step_diff = (curr - prev).abs() / prev.max(1.0);
            let two_step_drop_ok = if n >= 3 {
                let older = self.window_p95s[n - 3];
                (older - curr) / older.max(1.0) <= self.rel_tolerance
            } else {
                true
            };
            if step_diff <= self.rel_tolerance && two_step_drop_ok {
                return Some((true, "p95_stabilized"));
            }
        }

        if elapsed_secs >= self.max_warmup_secs {
            return Some((false, "max_warmup_reached"));
        }
        None
    }
}

struct WarmupOutcome {
    converged: bool,
    actual_seconds: f64,
    max_seconds: f64,
    warmup_requests: u64,
    reason: &'static str,
    aborted_reason: Option<&'static str>,
}

#[allow(clippy::too_many_arguments)]
async fn run_auto_warmup(
    execution: &Value,
    exec_arc: &Arc<Value>,
    run_id_arc: &Arc<String>,
    steps: &[Value],
    selection: &str,
    schedule: &Option<Vec<usize>>,
    cumulative: &[u64],
    w_sum: u64,
    rate: u64,
    dur_secs: u64,
    max_conc: usize,
    is_l2: bool,
    marker_arc: &Arc<Option<String>>,
    corr_arc: &Arc<Option<String>>,
    pool_opt: Option<&HttpConnPool>,
    tls_ctx: &TlsContext,
    policy: &RunPolicy,
) -> WarmupOutcome {
    let max_warmup_secs = ((dur_secs as f64) * 0.5).clamp(6.0, 20.0);
    let min_warmup_secs = 2.0_f64;
    let started = Instant::now();
    let warmup_agg = Arc::new(Mutex::new(AggState::new(started)));
    let (wu_stop_tx, wu_stop_rx) = watch::channel::<bool>(false);
    let mut drivers: JoinSet<()> = JoinSet::new();

    if let Some(workloads_arr) = execution
        .get("workloads")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
    {
        for wl in workloads_arr {
            let raw_w_rate = wl["iterations_per_second"].as_u64().unwrap_or(1);
            if raw_w_rate == 0 {
                continue;
            }
            let w_rate = raw_w_rate.max(1);
            let w_conc = wl["max_concurrency"]
                .as_u64()
                .map(|c| c as usize)
                .unwrap_or(max_conc)
                .max(1);
            let w_sel = wl
                .get("selection")
                .and_then(|v| v.as_str())
                .unwrap_or("sequence");
            let w_weighted = w_sel == "weighted";
            let w_steps = wl["steps"].as_array().cloned().unwrap_or_default();
            let w_weights: Vec<u64> = w_steps
                .iter()
                .map(|s| s.get("weight").and_then(|v| v.as_u64()).unwrap_or(1))
                .collect();
            let w_sched = if w_weighted {
                smooth_weighted_schedule(&w_weights, 200)
            } else {
                None
            };
            let mut w_cum = Vec::with_capacity(w_weights.len());
            let mut ww_sum = 0_u64;
            for w in &w_weights {
                ww_sum += *w;
                w_cum.push(ww_sum);
            }
            let mut wl_exec = execution.clone();
            if let Some(wh) = wl.get("headers_from_env").and_then(|v| v.as_object()) {
                let mut merged = wl_exec
                    .get("headers_from_env")
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();
                for (k, v) in wh {
                    merged.insert(k.clone(), v.clone());
                }
                wl_exec["headers_from_env"] = Value::Object(merged);
            }
            let wname = wl["name"].as_str().unwrap_or("workload").to_string();
            let ex_arc = Arc::new(wl_exec);
            let rid = Arc::clone(run_id_arc);
            let mh = Arc::clone(marker_arc);
            let ch = Arc::clone(corr_arc);
            let ag = Arc::clone(&warmup_agg);
            let p_opt = pool_opt.cloned();
            let t_ctx = tls_ctx.clone();
            let trace_w3c = policy.trace_w3c;
            let mut rx = wu_stop_rx.clone();
            let stps_arc = Arc::new(w_steps);
            let sch_arc = Arc::new(w_sched);
            let cum_arc = Arc::new(w_cum);

            drivers.spawn(async move {
                let sem = Arc::new(Semaphore::new(w_conc));
                let mut local_join: JoinSet<()> = JoinSet::new();
                let tick_ns = 1_000_000_000_u64 / w_rate;
                let mut interval = tokio::time::interval(Duration::from_nanos(tick_ns.max(1)));
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let mut iter: u64 = 0;
                loop {
                    tokio::select! {
                        biased;
                        _ = rx.changed() => {
                            if *rx.borrow() {
                                break;
                            }
                        }
                        _ = interval.tick() => {
                            if *rx.borrow() {
                                break;
                            }
                            if let Ok(permit) = Arc::clone(&sem).try_acquire_owned() {
                                let cur_iter = iter;
                                iter = iter.wrapping_add(1);
                                let ex = Arc::clone(&ex_arc);
                                let rid_c = Arc::clone(&rid);
                                let stps = Arc::clone(&stps_arc);
                                let sch = Arc::clone(&sch_arc);
                                let cum = Arc::clone(&cum_arc);
                                let mh_c = Arc::clone(&mh);
                                let ch_c = Arc::clone(&ch);
                                let ag_c = Arc::clone(&ag);
                                let task_pool = p_opt.clone();
                                let task_tls = t_ctx.clone();
                                let wn = wname.clone();
                                local_join.spawn(async move {
                                    let trace_id = format!("{}-wu-{wn}-{cur_iter}", rid_c.as_str());
                                    let mut extracted = HashMap::new();
                                    if w_weighted {
                                        let idx = pick_weighted_step(cur_iter, &sch, &cum, ww_sum);
                                        let _ = execute_step(
                                            &ex, &stps[idx], &rid_c, cur_iter, 1, &trace_id,
                                            &mut extracted, &ag_c, is_l2, mh_c.as_deref(), ch_c.as_deref(),
                                            task_pool.as_ref(), &task_tls, trace_w3c, None, None,
                                        ).await;
                                    } else {
                                        for step in stps.iter() {
                                            let _ = execute_step(
                                                &ex, step, &rid_c, cur_iter, 1, &trace_id,
                                                &mut extracted, &ag_c, is_l2, mh_c.as_deref(), ch_c.as_deref(),
                                                task_pool.as_ref(), &task_tls, trace_w3c, None, None,
                                            ).await;
                                        }
                                    }
                                    drop(permit);
                                });
                            }
                        }
                    }
                }
                let _ = tokio::time::timeout(Duration::from_secs(5), async {
                    while local_join.join_next().await.is_some() {}
                })
                .await;
                local_join.abort_all();
                while local_join.join_next().await.is_some() {}
            });
        }
    } else {
        let ex_arc = Arc::clone(exec_arc);
        let rid = Arc::clone(run_id_arc);
        let mh = Arc::clone(marker_arc);
        let ch = Arc::clone(corr_arc);
        let ag = Arc::clone(&warmup_agg);
        let p_opt = pool_opt.cloned();
        let t_ctx = tls_ctx.clone();
        let trace_w3c = policy.trace_w3c;
        let mut rx = wu_stop_rx.clone();
        let stps_arc = Arc::new(steps.to_vec());
        let sch_arc = Arc::new(schedule.clone());
        let cum_arc = Arc::new(cumulative.to_vec());
        let weighted = selection == "weighted";

        drivers.spawn(async move {
            let sem = Arc::new(Semaphore::new(max_conc));
            let mut local_join: JoinSet<()> = JoinSet::new();
            let tick_ns = 1_000_000_000_u64 / rate;
            let mut interval = tokio::time::interval(Duration::from_nanos(tick_ns.max(1)));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut iter: u64 = 0;
            loop {
                tokio::select! {
                    biased;
                    _ = rx.changed() => {
                        if *rx.borrow() {
                            break;
                        }
                    }
                    _ = interval.tick() => {
                        if *rx.borrow() {
                            break;
                        }
                        if let Ok(permit) = Arc::clone(&sem).try_acquire_owned() {
                            let cur_iter = iter;
                            iter = iter.wrapping_add(1);
                            let ex = Arc::clone(&ex_arc);
                            let rid_c = Arc::clone(&rid);
                            let stps = Arc::clone(&stps_arc);
                            let sch = Arc::clone(&sch_arc);
                            let cum = Arc::clone(&cum_arc);
                            let mh_c = Arc::clone(&mh);
                            let ch_c = Arc::clone(&ch);
                            let ag_c = Arc::clone(&ag);
                            let task_pool = p_opt.clone();
                            let task_tls = t_ctx.clone();
                            local_join.spawn(async move {
                                let trace_id = format!("{}-wu-{cur_iter}", rid_c.as_str());
                                let mut extracted = HashMap::new();
                                if weighted {
                                    let idx = pick_weighted_step(cur_iter, &sch, &cum, w_sum);
                                    let _ = execute_step(
                                        &ex, &stps[idx], &rid_c, cur_iter, 1, &trace_id,
                                        &mut extracted, &ag_c, is_l2, mh_c.as_deref(), ch_c.as_deref(),
                                        task_pool.as_ref(), &task_tls, trace_w3c, None, None,
                                    ).await;
                                } else {
                                    for step in stps.iter() {
                                        let _ = execute_step(
                                            &ex, step, &rid_c, cur_iter, 1, &trace_id,
                                            &mut extracted, &ag_c, is_l2, mh_c.as_deref(), ch_c.as_deref(),
                                            task_pool.as_ref(), &task_tls, trace_w3c, None, None,
                                        ).await;
                                    }
                                }
                                drop(permit);
                            });
                        }
                    }
                }
            }
            let _ = tokio::time::timeout(Duration::from_secs(5), async {
                while local_join.join_next().await.is_some() {}
            })
            .await;
            local_join.abort_all();
            while local_join.join_next().await.is_some() {}
        });
    }

    let mut tracker = WarmupConvergenceTracker::new(min_warmup_secs, max_warmup_secs, 4, 0.15);
    let mut last_sample_idx: usize = 0;
    let mut last_eval = Instant::now();
    let mut ticker = tokio::time::interval(Duration::from_millis(500));
    let mut converged = false;
    let reason: &'static str;
    let mut aborted_reason: Option<&'static str> = None;

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                if let Some(ref sf) = policy.stop_file {
                    if sf.exists() {
                        aborted_reason = Some("stop_file");
                        reason = "stop_file";
                        break;
                    }
                }
                let elapsed = started.elapsed().as_secs_f64();
                let (reqs, failed, latest_slice) = {
                    let st = warmup_agg.lock().unwrap();
                    let slice = if last_eval.elapsed() >= Duration::from_secs(2) || elapsed >= max_warmup_secs {
                        let s = st.latencies[last_sample_idx..].to_vec();
                        last_sample_idx = st.latencies.len();
                        Some(s)
                    } else {
                        None
                    };
                    (st.actual_requests, st.http_failed_requests, slice)
                };
                // Fail-fast during warmup if endpoint is fundamentally broken
                let err_limit = policy.max_error_rate.unwrap_or(0.50).max(0.20);
                if reqs >= 10 && (failed as f64 / reqs as f64) > err_limit {
                    aborted_reason = Some("error_rate");
                    reason = "error_rate";
                    break;
                }
                if policy.show_progress {
                    let mut err = std::io::stderr().lock();
                    let _ = write!(
                        err,
                        "\r\x1b[2K[lc warmup] {:>4.1}s/{:.0}s | {} reqs | stabilizing...",
                        elapsed.min(max_warmup_secs),
                        max_warmup_secs,
                        reqs
                    );
                    let _ = err.flush();
                }
                if let Some(slice) = latest_slice {
                    last_eval = Instant::now();
                    if let Some((conv, rsn)) = tracker.evaluate_window(elapsed, &slice) {
                        converged = conv;
                        reason = rsn;
                        break;
                    }
                }
            }
            _ = tokio::signal::ctrl_c() => {
                aborted_reason = Some("user_cancelled");
                reason = "user_cancelled";
                break;
            }
        }
    }

    let _ = wu_stop_tx.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(6), async {
        while drivers.join_next().await.is_some() {}
    })
    .await;
    drivers.abort_all();
    while drivers.join_next().await.is_some() {}

    let actual_seconds = started.elapsed().as_secs_f64();
    let warmup_requests = warmup_agg.lock().unwrap().actual_requests;
    if policy.show_progress {
        let mut err = std::io::stderr().lock();
        if aborted_reason.is_none() {
            let status_txt = if converged {
                format!("converged in {actual_seconds:.1}s")
            } else {
                format!("cap {max_warmup_secs:.0}s reached")
            };
            let _ = writeln!(
                err,
                "\r\x1b[2K[lc warmup] {status_txt} ({warmup_requests} reqs) -> measurement started"
            );
        } else {
            let _ = write!(err, "\r\x1b[2K");
        }
        let _ = err.flush();
    }

    WarmupOutcome {
        converged,
        actual_seconds,
        max_seconds: max_warmup_secs,
        warmup_requests,
        reason,
        aborted_reason,
    }
}
