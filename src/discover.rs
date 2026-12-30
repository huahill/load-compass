//! Native stepped ceiling discovery (`lc discover`) with client + live server/node
//! backpressure guards, automatic Sweet Spot / Saturation Knee detection, and
//! evidence-backed Kubernetes sizing basis.

use crate::engine::{
    run_execution, RunPolicy, DISCOVER_L2_REMOTE_MAX_CONCURRENCY, DISCOVER_L2_REMOTE_MAX_RATE,
    DISCOVER_L2_REMOTE_MAX_TOTAL_REQUESTS, DISCOVER_REMOTE_MAX_CONCURRENCY,
    DISCOVER_REMOTE_MAX_RATE, DISCOVER_REMOTE_MAX_TOTAL_REQUESTS,
};
use crate::i18n::{self, Lang};
use chrono::Utc;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;
use uuid::Uuid;

const MAX_TIERS: usize = 20;
const LOCAL_MAX_RATE: i64 = 1000;
const LOCAL_MAX_CONCURRENCY: i64 = 1000;
const LOCAL_MAX_TOTAL_REQUESTS: i64 = 1_000_000;
const REMOTE_STATIC_MAX_RATE: i64 = 50;
const REMOTE_STATIC_MAX_CONCURRENCY: i64 = 50;
const REMOTE_STATIC_MAX_TOTAL_REQUESTS: i64 = 10_000;
const L2_REMOTE_STATIC_MAX_RATE: i64 = 20;
const L2_REMOTE_STATIC_MAX_CONCURRENCY: i64 = 100;
const L2_REMOTE_STATIC_MAX_TOTAL_REQUESTS: i64 = 2_000;

pub fn parse_rates_csv(raw: &str) -> Result<Vec<i64>, String> {
    let mut rates = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val: i64 = trimmed
            .parse()
            .map_err(|_| format!("invalid rate '{trimmed}'; expected positive integer RPS"))?;
        if !(1..=LOCAL_MAX_RATE).contains(&val) {
            return Err(format!(
                "rate {val} out of supported range (1..={LOCAL_MAX_RATE})"
            ));
        }
        if let Some(&prev) = rates.last() {
            if val <= prev {
                return Err(format!(
                    "--rates must be strictly ascending (got {val} after {prev})"
                ));
            }
        }
        rates.push(val);
    }
    if rates.len() < 2 {
        return Err("--rates requires at least 2 ascending tiers (e.g. 50,100,160)".into());
    }
    if rates.len() > MAX_TIERS {
        return Err(format!("--rates supports at most {MAX_TIERS} tiers"));
    }
    Ok(rates)
}

pub fn validate_telemetry_url(raw: &str) -> Result<String, String> {
    let parsed = Url::parse(raw.trim()).map_err(|_| {
        "telemetry URL must be a plain HTTP/HTTPS origin without credentials or query".to_string()
    })?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(
            "telemetry URL must be a plain HTTP/HTTPS origin without credentials or query".into(),
        );
    }
    let host = parsed.host_str().ok_or_else(|| {
        "telemetry URL must be a plain HTTP/HTTPS origin without credentials or query".to_string()
    })?;
    let path = parsed.path().trim_end_matches('/');
    let origin = match parsed.port() {
        Some(p) => format!("{}://{host}:{p}{path}", parsed.scheme()),
        None => format!("{}://{host}{path}", parsed.scheme()),
    };
    Ok(origin)
}

#[derive(Debug, Clone)]
pub struct DiscoverConfig {
    pub execution: Value,
    pub rates: Vec<i64>,
    pub step_duration: Option<i64>,
    pub max_concurrency: Option<i64>,
    pub cooldown_seconds: f64,
    pub policy: RunPolicy,
    pub dry_run: bool,
    pub out_dir: PathBuf,
}

pub fn validate_discover_limits(cfg: &DiscoverConfig) -> Result<(), String> {
    let scope = cfg.execution["target_scope"].as_str().unwrap_or("loopback");
    let level = cfg.execution["level"].as_str().unwrap_or("L1");
    let is_write = matches!(level, "L2" | "L3");
    let rpi = cfg.execution["load"]["requests_per_iteration"]
        .as_i64()
        .unwrap_or(1)
        .max(1);
    let dur = cfg.step_duration.unwrap_or_else(|| {
        cfg.execution["load"]["duration_seconds"]
            .as_i64()
            .unwrap_or(10)
    });
    if !(1..=600).contains(&dur) {
        return Err("--step-duration must be between 1 and 600 seconds".into());
    }
    let has_server_guard = cfg
        .policy
        .server_guard
        .as_ref()
        .is_some_and(|sg| sg.max_host_cpu_ratio.is_some() || sg.max_pod_memory_ratio.is_some());
    let max_rate = *cfg.rates.last().unwrap_or(&1);
    let base_conc = cfg.max_concurrency.unwrap_or_else(|| {
        cfg.execution["load"]["max_concurrency"]
            .as_i64()
            .unwrap_or(10)
    });
    if !(1..=LOCAL_MAX_CONCURRENCY).contains(&base_conc) {
        return Err(format!(
            "--max-concurrency must be between 1 and {LOCAL_MAX_CONCURRENCY}"
        ));
    }

    if scope == "remote_authorized" {
        let (rate_cap, conc_cap, tot_cap) = if has_server_guard {
            if is_write {
                (
                    DISCOVER_L2_REMOTE_MAX_RATE,
                    DISCOVER_L2_REMOTE_MAX_CONCURRENCY,
                    DISCOVER_L2_REMOTE_MAX_TOTAL_REQUESTS,
                )
            } else {
                (
                    DISCOVER_REMOTE_MAX_RATE,
                    DISCOVER_REMOTE_MAX_CONCURRENCY,
                    DISCOVER_REMOTE_MAX_TOTAL_REQUESTS,
                )
            }
        } else if is_write {
            (
                L2_REMOTE_STATIC_MAX_RATE,
                L2_REMOTE_STATIC_MAX_CONCURRENCY,
                L2_REMOTE_STATIC_MAX_TOTAL_REQUESTS,
            )
        } else {
            (
                REMOTE_STATIC_MAX_RATE,
                REMOTE_STATIC_MAX_CONCURRENCY,
                REMOTE_STATIC_MAX_TOTAL_REQUESTS,
            )
        };
        if max_rate > rate_cap {
            if !has_server_guard {
                return Err(format!(
                    "remote discovery above {rate_cap} req/s requires a live server backpressure guard (--max-host-cpu-ratio or --max-pod-memory-ratio)"
                ));
            }
            return Err(format!(
                "max tier rate {max_rate} exceeds guarded remote discovery ceiling ({rate_cap} req/s)"
            ));
        }
        if base_conc > conc_cap {
            return Err(format!(
                "concurrency {base_conc} exceeds remote discovery limit ({conc_cap})"
            ));
        }
        let max_tier_reqs = max_rate.saturating_mul(dur).saturating_mul(rpi);
        if max_tier_reqs > tot_cap {
            return Err(format!(
                "tier request budget ({max_tier_reqs}) exceeds remote discovery cap ({tot_cap})"
            ));
        }
    } else {
        let max_tier_reqs = max_rate.saturating_mul(dur).saturating_mul(rpi);
        if max_tier_reqs > LOCAL_MAX_TOTAL_REQUESTS {
            return Err(format!(
                "tier request budget ({max_tier_reqs}) exceeds local hard cap ({LOCAL_MAX_TOTAL_REQUESTS})"
            ));
        }
    }
    Ok(())
}

fn round_opt(v: Option<f64>, places: i32) -> Option<f64> {
    let f = v?;
    if !f.is_finite() {
        return None;
    }
    let factor = 10_f64.powi(places);
    Some((f * factor).round() / factor)
}

fn write_json(path: &Path, val: &Value) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(val).map_err(|e| e.to_string())?;
    text.push('\n');
    fs::write(path, text).map_err(|e| format!("failed to write {}: {e}", path.display()))
}

fn build_tier_execution(
    base: &Value,
    target_rate: i64,
    dur: i64,
    max_conc_override: Option<i64>,
    conc_cap: i64,
) -> Value {
    let mut tier = base.clone();
    let rpi = tier["load"]["requests_per_iteration"]
        .as_i64()
        .unwrap_or(1)
        .max(1);
    let iterations = target_rate.saturating_mul(dur);
    let req_count = iterations.saturating_mul(rpi);
    let base_conc = tier["load"]["max_concurrency"].as_i64().unwrap_or(10);
    let target_conc = max_conc_override
        .unwrap_or_else(|| base_conc.max(target_rate).min(conc_cap))
        .clamp(1, conc_cap);
    let prev_max_tot = tier["load"]["max_total_requests"]
        .as_i64()
        .unwrap_or(req_count);
    tier["load"]["iterations_per_second"] = json!(target_rate);
    tier["load"]["duration_seconds"] = json!(dur);
    tier["load"]["iterations"] = json!(iterations);
    tier["load"]["request_count"] = json!(req_count);
    tier["load"]["max_total_requests"] = json!(prev_max_tot.max(req_count));
    tier["load"]["max_concurrency"] = json!(target_conc);
    tier
}

fn round_up_cpu(cores: f64) -> f64 {
    let steps = (cores.max(0.25) * 4.0).ceil();
    (steps / 4.0).clamp(0.25, 64.0)
}

fn round_up_mib(mib: f64) -> i64 {
    let raw = mib.max(256.0);
    let bucket = ((raw / 128.0).ceil() as i64) * 128;
    bucket.clamp(256, 65_536)
}

fn compute_sizing_basis(
    execution: &Value,
    tiers: &[Value],
    sweet_spot: Option<&Value>,
    telemetry_meta: &Value,
) -> Value {
    let level = execution["level"].as_str().unwrap_or("L1");
    let rpi = execution["load"]["requests_per_iteration"]
        .as_f64()
        .unwrap_or(1.0)
        .max(1.0);
    let replicas = telemetry_meta["replicas"].as_i64().unwrap_or(1).max(1);
    let observed_cpu_limit = telemetry_meta["limits_per_replica"]["cpu"].as_f64();
    let observed_mem_limit = telemetry_meta["limits_per_replica"]["memory"].as_f64();

    let sweet_rps = sweet_spot
        .and_then(|s| s["achieved_rps"].as_f64())
        .or_else(|| {
            tiers
                .iter()
                .filter_map(|t| t["achieved_rps"].as_f64())
                .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))))
        });
    let peak_rps = tiers
        .iter()
        .filter_map(|t| t["achieved_rps"].as_f64())
        .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));

    let peak_pod_cpu_cores = tiers
        .iter()
        .filter_map(|t| t["peak_pod_cpu_cores"].as_f64())
        .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));
    let peak_pod_mem_mib = tiers
        .iter()
        .filter_map(|t| t["peak_pod_memory_mib"].as_f64())
        .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));
    let peak_host_cpu_ratio = tiers
        .iter()
        .filter_map(|t| t["peak_host_cpu_ratio"].as_f64())
        .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));

    let per_replica_cpu = peak_pod_cpu_cores.map(|c| c / replicas as f64);
    let per_replica_mem = peak_pod_mem_mib.map(|m| m / replicas as f64);

    let cpu_req = round_up_cpu(
        per_replica_cpu
            .map(|c| c * 0.65)
            .or_else(|| observed_cpu_limit.map(|l| l * 0.5))
            .unwrap_or(0.5),
    );
    let cpu_lim = round_up_cpu(
        per_replica_cpu
            .map(|c| c * 1.4)
            .or(observed_cpu_limit)
            .unwrap_or(cpu_req * 2.0)
            .max(cpu_req * 2.0),
    );
    let mem_req = round_up_mib(
        per_replica_mem
            .map(|m| m * 1.25)
            .or_else(|| observed_mem_limit.map(|l| l * 0.5))
            .unwrap_or(512.0),
    );
    let mem_lim = round_up_mib(
        per_replica_mem
            .map(|m| m * 1.6)
            .or(observed_mem_limit)
            .unwrap_or((mem_req as f64) * 1.5)
            .max(mem_req as f64),
    );

    let single_replica_sweet_rps = sweet_rps.map(|r| r / replicas as f64);
    let business_tps = sweet_rps.map(|r| r / rpi);

    let mut mocked_deps: Vec<String> = Vec::new();
    if let Some(deps) = execution
        .get("isolation")
        .and_then(|v| v.get("dependencies"))
        .and_then(|v| v.as_array())
    {
        for dep in deps {
            if dep["mode"].as_str() == Some("mock") {
                if let Some(name) = dep["name"].as_str() {
                    mocked_deps.push(name.to_string());
                }
            }
        }
    }

    let ha_replicas = 2_i64.max(replicas);
    let hpa_max = (ha_replicas * 2).clamp(4, 12);

    json!({
        "observed_replicas": replicas,
        "limits_per_replica": {
            "cpu": observed_cpu_limit,
            "memory": observed_mem_limit,
        },
        "sweet_spot_rps": round_opt(sweet_rps, 2),
        "peak_achieved_rps": round_opt(peak_rps, 2),
        "single_replica_sweet_spot_rps": round_opt(single_replica_sweet_rps, 2),
        "throughput_mapping": {
            "http_qps": round_opt(sweet_rps, 2),
            "business_tps": round_opt(business_tps, 2),
            "requests_per_iteration": rpi,
            "level": level,
        },
        "observed_peaks": {
            "pod_cpu_cores": round_opt(peak_pod_cpu_cores, 4),
            "pod_memory_mib": round_opt(peak_pod_mem_mib, 2),
            "host_cpu_ratio": round_opt(peak_host_cpu_ratio, 4),
        },
        "recommended_ha_baseline": {
            "replicas": ha_replicas,
            "cpu_request_cores": cpu_req,
            "cpu_limit_cores": cpu_lim,
            "memory_request_mib": mem_req,
            "memory_limit_mib": mem_lim,
            "estimated_cluster_sweet_spot_rps": round_opt(single_replica_sweet_rps.map(|r| r * ha_replicas as f64), 2),
        },
        "recommended_hpa_peak": {
            "min_replicas": ha_replicas,
            "max_replicas": hpa_max,
            "target_cpu_utilization_pct": 65,
            "estimated_peak_envelope_rps": round_opt(single_replica_sweet_rps.map(|r| r * hpa_max as f64), 2),
        },
        "mocked_dependencies": mocked_deps,
    })
}

pub async fn run_discovery(cfg: &DiscoverConfig) -> Result<Value, String> {
    validate_discover_limits(cfg)?;

    let scope = cfg.execution["target_scope"].as_str().unwrap_or("loopback");
    let level = cfg.execution["level"].as_str().unwrap_or("L1");
    let is_write = matches!(level, "L2" | "L3");
    let dur = cfg.step_duration.unwrap_or_else(|| {
        cfg.execution["load"]["duration_seconds"]
            .as_i64()
            .unwrap_or(10)
    });
    let has_server_guard = cfg
        .policy
        .server_guard
        .as_ref()
        .is_some_and(|sg| sg.max_host_cpu_ratio.is_some() || sg.max_pod_memory_ratio.is_some());
    let conc_cap = if scope == "remote_authorized" {
        if has_server_guard {
            if is_write {
                DISCOVER_L2_REMOTE_MAX_CONCURRENCY
            } else {
                DISCOVER_REMOTE_MAX_CONCURRENCY
            }
        } else if is_write {
            L2_REMOTE_STATIC_MAX_CONCURRENCY
        } else {
            REMOTE_STATIC_MAX_CONCURRENCY
        }
    } else {
        LOCAL_MAX_CONCURRENCY
    };

    let telemetry_meta = cfg
        .policy
        .server_guard
        .as_ref()
        .map(|sg| sg.source.metadata_json())
        .unwrap_or_else(|| json!({"source": Value::Null, "replicas": 1, "limits_per_replica": {"cpu": Value::Null, "memory": Value::Null}}));

    let discovery_id = Uuid::new_v4().simple().to_string();
    let started_at = Utc::now().to_rfc3339();
    let mut tiers: Vec<Value> = Vec::new();
    let mut baseline_p95_ms: Option<f64> = None;
    let mut stop_reason = if cfg.dry_run {
        "dry_run".to_string()
    } else {
        "completed_all_tiers".to_string()
    };

    let max_err_thresh = cfg.policy.max_error_rate.unwrap_or(0.01);
    let max_term_thresh = cfg.policy.max_terminal_failure_rate.unwrap_or(0.01);
    let max_host_cpu = cfg
        .policy
        .server_guard
        .as_ref()
        .and_then(|sg| sg.max_host_cpu_ratio);
    let max_pod_mem = cfg
        .policy
        .server_guard
        .as_ref()
        .and_then(|sg| sg.max_pod_memory_ratio);

    for (idx, &rate) in cfg.rates.iter().enumerate() {
        let tier_num = idx + 1;
        let tier_dir_name = format!("tier-{tier_num:02}");
        let tier_exec =
            build_tier_execution(&cfg.execution, rate, dur, cfg.max_concurrency, conc_cap);
        let rpi = tier_exec["load"]["requests_per_iteration"]
            .as_f64()
            .unwrap_or(1.0);
        let target_rps = rate as f64 * rpi;

        if cfg.dry_run {
            tiers.push(json!({
                "tier": tier_num,
                "artifact_dir": tier_dir_name,
                "target_iterations_per_second": rate,
                "target_rps": target_rps,
                "duration_seconds": dur,
                "max_concurrency": tier_exec["load"]["max_concurrency"],
                "health": "planned",
                "status": "dry-run",
                "stop_reason": Value::Null,
                "knee_reason": Value::Null,
            }));
            continue;
        }

        let tier_path = cfg.out_dir.join(&tier_dir_name);
        fs::create_dir_all(&tier_path)
            .map_err(|e| format!("failed to create {}: {e}", tier_path.display()))?;
        if cfg.policy.show_progress {
            eprintln!(
                "[lc discover] Tier {tier_num}/{} starting: target {target_rps:.0} rps ({dur}s)...",
                cfg.rates.len()
            );
        }
        let tier_run_id = format!("{}-t{tier_num:02}", &discovery_id[..16]);
        let outcome = run_execution(&tier_exec, &tier_run_id, &cfg.policy, false).await;

        if let Some(ref metrics_doc) = outcome.metrics_doc {
            write_json(&tier_path.join("metrics.json"), metrics_doc)?;
        }
        write_json(&tier_path.join("execution.json"), &outcome.descriptor)?;

        let desc = &outcome.descriptor;
        let summary = &desc["summary"];
        let actual_dur = desc["window"]["actual_duration_seconds"]
            .as_f64()
            .unwrap_or(dur as f64)
            .max(0.001);
        let actual_reqs = summary["actual_requests"].as_u64().unwrap_or(0);
        let http_failed = summary["http_failed_requests"].as_u64().unwrap_or(0);
        let biz_ok = summary["business_ok_requests"].as_u64().unwrap_or(0);
        let biz_fail = summary["business_failed_requests"].as_u64().unwrap_or(0);
        let dropped = summary["dropped_iterations"].as_u64().unwrap_or(0);
        let achieved_rps = actual_reqs as f64 / actual_dur;
        let error_rate = if actual_reqs > 0 {
            http_failed as f64 / actual_reqs as f64
        } else {
            0.0
        };
        let biz_tot = biz_ok + biz_fail;
        let biz_success_rate = if biz_tot > 0 {
            Some(biz_ok as f64 / biz_tot as f64)
        } else {
            None
        };
        let p50_ms = summary["latency_ms"]["p50"].as_f64();
        let p95_ms = summary["latency_ms"]["p95"].as_f64();
        let p99_ms = summary["latency_ms"]["p99"].as_f64();
        let max_ms = summary["latency_ms"]["max"].as_f64();

        let l2 = summary.get("l2_metrics");
        let submit_p95_ms = l2.and_then(|m| m["submit_latency_ms"]["p95"].as_f64());
        let completion_p95_ms = l2.and_then(|m| m["completion_latency_ms"]["p95"].as_f64());
        let term_ok = l2.and_then(|m| m["terminal_ok"].as_u64()).unwrap_or(0);
        let term_fail = l2.and_then(|m| m["terminal_failed"].as_u64()).unwrap_or(0);
        let term_tot = term_ok + term_fail;
        let term_fail_rate = if term_tot > 0 {
            Some(term_fail as f64 / term_tot as f64)
        } else {
            None
        };

        let srv = desc.get("server_telemetry");
        let peak_host_cpu_ratio = srv.and_then(|s| s["peak_host_cpu_ratio"].as_f64());
        let peak_pod_cpu_cores = srv.and_then(|s| s["peak_pod_cpu_cores"].as_f64());
        let peak_pod_cpu_ratio = srv.and_then(|s| s["peak_pod_cpu_ratio"].as_f64());
        let peak_pod_memory_mib = srv.and_then(|s| s["peak_pod_memory_mib"].as_f64());
        let peak_pod_memory_ratio = srv.and_then(|s| s["peak_pod_memory_ratio"].as_f64());

        let tier_status = desc["status"].as_str().unwrap_or("unknown");
        let tier_reason = desc["reason"].as_str().unwrap_or("process_exit");

        let mut health = "healthy";
        let mut knee_reason: Option<String> = None;

        if tier_status == "stopped" {
            health = "breached";
            knee_reason = Some(tier_reason.to_string());
        } else if let (Some(max_h), Some(obs_h)) = (max_host_cpu, peak_host_cpu_ratio) {
            if obs_h >= max_h {
                health = "breached";
                knee_reason = Some("host_cpu_guard".into());
            }
        }
        if health == "healthy" {
            if let (Some(max_m), Some(obs_m)) = (max_pod_mem, peak_pod_memory_ratio) {
                if obs_m >= max_m {
                    health = "breached";
                    knee_reason = Some("pod_memory_guard".into());
                }
            }
        }
        if health == "healthy" && error_rate > max_err_thresh {
            health = "breached";
            knee_reason = Some("error_rate".into());
        }
        if health == "healthy" && term_fail_rate.is_some_and(|r| r > max_term_thresh) {
            health = "breached";
            knee_reason = Some("terminal_failure_rate".into());
        }
        if health == "healthy" {
            if let (Some(max_p95), Some(obs_p95)) = (cfg.policy.max_p95_latency_ms, p95_ms) {
                if obs_p95 > max_p95 {
                    health = "breached";
                    knee_reason = Some("latency_p95".into());
                }
            }
        }
        if health == "healthy" && achieved_rps < target_rps * 0.85 {
            health = "degraded";
            knee_reason = Some("throughput_shortfall".into());
        }
        if health == "healthy" {
            if let (Some(base_p95), Some(cur_p95)) = (baseline_p95_ms, p95_ms) {
                if idx > 0 && cur_p95 >= (base_p95 * 2.5).max(50.0) {
                    health = "degraded";
                    knee_reason = Some("latency_knee".into());
                }
            }
        }

        if idx == 0 && health == "healthy" {
            baseline_p95_ms = p95_ms;
        }
        if cfg.policy.show_progress {
            let p95_s = p95_ms
                .map(|v| format!("{v:.1}ms"))
                .unwrap_or_else(|| "—".into());
            let host_s = peak_host_cpu_ratio
                .map(|v| format!(" | host {:.0}%", v * 100.0))
                .unwrap_or_default();
            let reason_s = knee_reason
                .as_deref()
                .map(|r| format!(" ({r})"))
                .unwrap_or_default();
            eprintln!(
                "[lc discover] Tier {tier_num}/{} done: {achieved_rps:.1} rps | P95 {p95_s} | err {:.1}%{host_s} | {health}{reason_s}",
                cfg.rates.len(),
                error_rate * 100.0,
            );
        }

        tiers.push(json!({
            "tier": tier_num,
            "artifact_dir": tier_dir_name,
            "run": tier_run_id,
            "target_iterations_per_second": rate,
            "target_rps": round_opt(Some(target_rps), 2),
            "achieved_rps": round_opt(Some(achieved_rps), 2),
            "duration_seconds": round_opt(Some(actual_dur), 3),
            "max_concurrency": tier_exec["load"]["max_concurrency"],
            "actual_requests": actual_reqs,
            "http_failed_requests": http_failed,
            "error_rate": round_opt(Some(error_rate), 4),
            "business_success_rate": round_opt(biz_success_rate, 4),
            "dropped_iterations": dropped,
            "p50_ms": round_opt(p50_ms, 3),
            "p95_ms": round_opt(p95_ms, 3),
            "p99_ms": round_opt(p99_ms, 3),
            "max_ms": round_opt(max_ms, 3),
            "submit_p95_ms": round_opt(submit_p95_ms, 3),
            "completion_p95_ms": round_opt(completion_p95_ms, 3),
            "terminal_failure_rate": round_opt(term_fail_rate, 4),
            "peak_host_cpu_ratio": round_opt(peak_host_cpu_ratio, 4),
            "peak_pod_cpu_cores": round_opt(peak_pod_cpu_cores, 4),
            "peak_pod_cpu_ratio": round_opt(peak_pod_cpu_ratio, 4),
            "peak_pod_memory_mib": round_opt(peak_pod_memory_mib, 2),
            "peak_pod_memory_ratio": round_opt(peak_pod_memory_ratio, 4),
            "status": tier_status,
            "stop_reason": tier_reason,
            "health": health,
            "knee_reason": knee_reason,
        }));

        if health != "healthy" {
            stop_reason = knee_reason.unwrap_or_else(|| tier_reason.to_string());
            break;
        }
        if idx + 1 < cfg.rates.len() && cfg.cooldown_seconds > 0.0 {
            tokio::time::sleep(Duration::from_secs_f64(cfg.cooldown_seconds)).await;
        }
    }

    let sweet_spot = tiers
        .iter()
        .rev()
        .find(|t| t["health"].as_str() == Some("healthy"))
        .cloned();
    let saturation_knee = tiers
        .iter()
        .find(|t| matches!(t["health"].as_str(), Some("degraded" | "breached")))
        .cloned();
    let sizing_basis =
        compute_sizing_basis(&cfg.execution, &tiers, sweet_spot.as_ref(), &telemetry_meta);

    let overall_status = if cfg.dry_run {
        "dry-run"
    } else if sweet_spot.is_some() && saturation_knee.is_some() {
        "knee_detected"
    } else if sweet_spot.is_some() {
        "ceiling_not_reached"
    } else {
        "breached_at_first_tier"
    };

    Ok(json!({
        "schema": 1,
        "kind": "discovery",
        "discovery_id": discovery_id,
        "level": level,
        "scenario": cfg.execution["scenario"],
        "target": cfg.execution["target"],
        "target_scope": scope,
        "started_at": started_at,
        "ended_at": Utc::now().to_rfc3339(),
        "planned_rates": cfg.rates,
        "step_duration_seconds": dur,
        "cooldown_seconds": cfg.cooldown_seconds,
        "guards": {
            "max_error_rate": cfg.policy.max_error_rate,
            "max_stale_seconds": cfg.policy.max_stale_seconds,
            "max_p95_latency_ms": cfg.policy.max_p95_latency_ms,
            "max_terminal_failure_rate": cfg.policy.max_terminal_failure_rate,
            "max_host_cpu_ratio": max_host_cpu,
            "max_pod_memory_ratio": max_pod_mem,
            "stop_file": cfg.policy.stop_file.is_some(),
        },
        "telemetry_metadata": telemetry_meta,
        "status": overall_status,
        "stop_reason": stop_reason,
        "sweet_spot": sweet_spot.unwrap_or(Value::Null),
        "saturation_knee": saturation_knee.unwrap_or(Value::Null),
        "tiers": tiers,
        "sizing_basis": sizing_basis,
    }))
}

pub fn discovery_markdown_lang(doc: &Value, lang: Lang) -> String {
    i18n::discovery_markdown_lang(doc, lang)
}
