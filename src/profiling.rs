use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::cluster::{kubectl_get_raw, CollectArgs};
use crate::observations::{identifier, require, InputError, Result};

#[derive(Debug, Clone)]
pub struct ProfileCollectArgs {
    pub input: Option<PathBuf>,
    pub execution: Option<PathBuf>,
    pub backend_url: Option<String>,
    pub kubeconfig: Option<PathBuf>,
    pub context: Option<String>,
    pub profile_namespace: Option<String>,
    pub profile_service: Option<String>,
    pub profile_port: u16,
    pub query: Option<String>,
    pub from_unix: Option<i64>,
    pub until_unix: Option<i64>,
    pub top_n: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HotFunction {
    pub function: String,
    pub self_pct: f64,
    pub cum_pct: f64,
    pub samples: u64,
}

fn sanitize_fn_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string();
    if cleaned.len() > 240 {
        cleaned.chars().take(240).collect()
    } else {
        cleaned
    }
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

/// Parse Pyroscope `/pyroscope/render?format=json` Flamebearer response into sorted top hot functions.
pub fn parse_pyroscope_json(doc: &Value, top_n: usize) -> Result<(u64, Vec<HotFunction>)> {
    let fb = doc
        .get("flamebearer")
        .and_then(|v| v.as_object())
        .ok_or_else(|| InputError("missing flamebearer object in Pyroscope JSON".into()))?;
    let names: Vec<&str> = fb
        .get("names")
        .and_then(|v| v.as_array())
        .ok_or_else(|| InputError("missing flamebearer.names array".into()))?
        .iter()
        .map(|v| v.as_str().unwrap_or(""))
        .collect();
    let levels = fb
        .get("levels")
        .and_then(|v| v.as_array())
        .ok_or_else(|| InputError("missing flamebearer.levels array".into()))?;
    let num_ticks = fb
        .get("numTicks")
        .and_then(|v| v.as_u64())
        .filter(|&n| n > 0)
        .unwrap_or(0);

    let mut self_map: BTreeMap<String, u64> = BTreeMap::new();
    let mut cum_map: BTreeMap<String, u64> = BTreeMap::new();
    let mut observed_total: u64 = 0;

    for (lvl_idx, lvl) in levels.iter().enumerate() {
        let Some(arr) = lvl.as_array() else {
            continue;
        };
        for tuple in arr.chunks_exact(4) {
            let total = tuple[1].as_u64().unwrap_or(0);
            let self_v = tuple[2].as_u64().unwrap_or(0);
            let name_idx = tuple[3].as_u64().unwrap_or(0) as usize;
            if lvl_idx == 0 {
                observed_total = observed_total.saturating_add(total);
            }
            let raw_name = names.get(name_idx).copied().unwrap_or("");
            let fname = sanitize_fn_name(raw_name);
            if fname.is_empty() || fname.eq_ignore_ascii_case("total") {
                continue;
            }
            if self_v > 0 {
                *self_map.entry(fname.clone()).or_insert(0) += self_v;
            }
            if total > 0 {
                let entry = cum_map.entry(fname).or_insert(0);
                *entry = (*entry).max(total);
            }
        }
    }

    let denom = if num_ticks > 0 {
        num_ticks
    } else {
        observed_total
    };
    require(denom > 0, "Pyroscope flamebearer contains zero samples")?;

    let mut funcs: Vec<HotFunction> = self_map
        .keys()
        .chain(cum_map.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|fname| {
            let s = self_map.get(fname).copied().unwrap_or(0);
            let c = cum_map.get(fname).copied().unwrap_or(s).max(s);
            HotFunction {
                function: fname.clone(),
                self_pct: round4((s as f64 / denom as f64).min(1.0)),
                cum_pct: round4((c as f64 / denom as f64).min(1.0)),
                samples: s,
            }
        })
        .collect();
    funcs.sort_by(|a, b| {
        b.self_pct
            .total_cmp(&a.self_pct)
            .then_with(|| b.cum_pct.total_cmp(&a.cum_pct))
            .then_with(|| a.function.cmp(&b.function))
    });
    funcs.truncate(top_n.clamp(1, 50));
    Ok((denom, funcs))
}

/// Parse folded/collapsed stack lines (`frame_a;frame_b;leaf_fn 42`), produced by
/// Async-Profiler, Linux `perf`, `cargo-flamegraph`, `py-spy`, and `pprof -raw`.
pub fn parse_folded_stacks(text: &str, top_n: usize) -> Result<(u64, Vec<HotFunction>)> {
    let mut self_map: BTreeMap<String, u64> = BTreeMap::new();
    let mut cum_map: BTreeMap<String, u64> = BTreeMap::new();
    let mut total: u64 = 0;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((stack_part, count_part)) = line.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let Ok(count) = count_part.trim().parse::<u64>() else {
            continue;
        };
        if count == 0 {
            continue;
        }
        let frames: Vec<String> = stack_part
            .split(';')
            .map(sanitize_fn_name)
            .filter(|f| !f.is_empty())
            .collect();
        if frames.is_empty() {
            continue;
        }
        total = total.saturating_add(count);
        if let Some(leaf) = frames.last() {
            *self_map.entry(leaf.clone()).or_insert(0) += count;
        }
        let mut seen_in_stack = std::collections::HashSet::new();
        for f in frames {
            if seen_in_stack.insert(f.clone()) {
                *cum_map.entry(f).or_insert(0) += count;
            }
        }
    }

    require(total > 0, "no valid folded stack samples found")?;
    let mut funcs: Vec<HotFunction> = cum_map
        .into_iter()
        .map(|(fname, cum)| {
            let s = self_map.get(&fname).copied().unwrap_or(0);
            HotFunction {
                function: fname,
                self_pct: round4((s as f64 / total as f64).min(1.0)),
                cum_pct: round4((cum as f64 / total as f64).min(1.0)),
                samples: s,
            }
        })
        .collect();
    funcs.sort_by(|a, b| {
        b.self_pct
            .total_cmp(&a.self_pct)
            .then_with(|| b.cum_pct.total_cmp(&a.cum_pct))
            .then_with(|| a.function.cmp(&b.function))
    });
    funcs.truncate(top_n.clamp(1, 50));
    Ok((total, funcs))
}

/// Parse `go tool pprof -top` / `pprof` flat/cum percentage text output.
pub fn parse_pprof_top_text(text: &str, top_n: usize) -> Result<(u64, Vec<HotFunction>)> {
    let mut funcs: Vec<HotFunction> = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with("Showing")
            || line.starts_with("Type:")
            || line.starts_with("Time:")
            || line.starts_with("Duration:")
            || line.starts_with("flat")
        {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 6 {
            continue;
        }
        if !parts[1].ends_with('%') || !parts[2].ends_with('%') || !parts[4].ends_with('%') {
            continue;
        }
        let Ok(flat_pct) = parts[1].trim_end_matches('%').parse::<f64>() else {
            continue;
        };
        let Ok(cum_pct) = parts[4].trim_end_matches('%').parse::<f64>() else {
            continue;
        };
        let fname = sanitize_fn_name(&parts[5..].join(" "));
        if fname.is_empty() {
            continue;
        }
        let samples = (flat_pct.max(0.0) * 100.0).round() as u64;
        funcs.push(HotFunction {
            function: fname,
            self_pct: round4((flat_pct / 100.0).clamp(0.0, 1.0)),
            cum_pct: round4((cum_pct / 100.0).clamp(0.0, 1.0)),
            samples,
        });
    }
    require(!funcs.is_empty(), "no valid pprof -top rows found")?;
    funcs.sort_by(|a, b| {
        b.self_pct
            .total_cmp(&a.self_pct)
            .then_with(|| b.cum_pct.total_cmp(&a.cum_pct))
            .then_with(|| a.function.cmp(&b.function))
    });
    funcs.truncate(top_n.clamp(1, 50));
    Ok((10_000, funcs))
}

/// Auto-detect and parse an offline profile artifact (normalized `profile.json`,
/// Pyroscope Flamebearer JSON, `pprof -top` text, or folded stacks).
pub fn parse_offline_profile(path: &Path, top_n: usize) -> Result<Value> {
    require(
        path.is_file(),
        &format!("profile input file not found: {}", path.display()),
    )?;
    let raw = fs::read_to_string(path)
        .map_err(|e| InputError(format!("failed to read profile {}: {e}", path.display())))?;

    if let Ok(doc) = serde_json::from_str::<Value>(&raw) {
        if doc
            .get("top_functions")
            .and_then(|v| v.as_array())
            .is_some()
        {
            // Normalized profile.json: sanitize and re-sort
            let mut funcs: Vec<HotFunction> = doc["top_functions"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|item| {
                    let fname = sanitize_fn_name(item["function"].as_str()?);
                    if fname.is_empty() {
                        return None;
                    }
                    let self_pct = item["self_pct"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0);
                    let cum_pct = item["cum_pct"]
                        .as_f64()
                        .unwrap_or(self_pct)
                        .clamp(self_pct, 1.0);
                    let samples = item["samples"].as_u64().unwrap_or(0);
                    Some(HotFunction {
                        function: fname,
                        self_pct: round4(self_pct),
                        cum_pct: round4(cum_pct),
                        samples,
                    })
                })
                .collect();
            require(!funcs.is_empty(), "profile.json top_functions is empty")?;
            funcs.sort_by(|a, b| b.self_pct.total_cmp(&a.self_pct));
            funcs.truncate(top_n.clamp(1, 50));
            return Ok(build_profile_doc(
                doc["source"].as_str().unwrap_or("profile-json"),
                doc["backend"].as_str().unwrap_or("offline"),
                doc["query"].as_str(),
                doc.pointer("/window/start_unix").and_then(|v| v.as_i64()),
                doc.pointer("/window/end_unix").and_then(|v| v.as_i64()),
                doc["total_samples"].as_u64().unwrap_or(0),
                &funcs,
            ));
        }
        if doc.get("flamebearer").is_some() {
            let (total, funcs) = parse_pyroscope_json(&doc, top_n)?;
            return Ok(build_profile_doc(
                "pyroscope",
                "offline",
                None,
                None,
                None,
                total,
                &funcs,
            ));
        }
        return Err(InputError(
            "JSON profile must contain either flamebearer (Pyroscope) or top_functions (LoadCompass profile.json)".into(),
        ));
    }

    if let Ok((total, funcs)) = parse_pprof_top_text(&raw, top_n) {
        return Ok(build_profile_doc(
            "pprof-top",
            "offline",
            None,
            None,
            None,
            total,
            &funcs,
        ));
    }

    if let Ok((total, funcs)) = parse_folded_stacks(&raw, top_n) {
        return Ok(build_profile_doc(
            "folded", "offline", None, None, None, total, &funcs,
        ));
    }

    Err(InputError(
        "unrecognized profile format; expected Pyroscope JSON, `pprof -top` text, folded stacks, or profile.json".into(),
    ))
}

fn build_profile_doc(
    source: &str,
    backend: &str,
    query: Option<&str>,
    start_unix: Option<i64>,
    end_unix: Option<i64>,
    total_samples: u64,
    funcs: &[HotFunction],
) -> Value {
    let items: Vec<Value> = funcs
        .iter()
        .map(|f| {
            json!({
                "function": f.function,
                "self_pct": f.self_pct,
                "cum_pct": f.cum_pct,
                "samples": f.samples,
            })
        })
        .collect();
    json!({
        "schema": 1,
        "level": "profile",
        "source": source,
        "backend": backend,
        "query": query,
        "window": {
            "start_unix": start_unix,
            "end_unix": end_unix,
        },
        "total_samples": total_samples,
        "top_functions": items,
    })
}

/// Collect a read-only CPU profile summary either offline (`--input`) or from a
/// historical Pyroscope server (direct `--backend-url` for any environment or
/// Kubernetes API Service Proxy via `--kubeconfig`). Never triggers intrusive live profiling.
pub fn collect_profile(args: &ProfileCollectArgs) -> Result<Value> {
    if let Some(ref input_path) = args.input {
        return parse_offline_profile(input_path, args.top_n);
    }

    let query = args
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            InputError("specify --input <file> or --query <pyroscope_query> with --backend-url/--kubeconfig".into())
        })?;
    require(
        !query.chars().any(|c| matches!(c, '\n' | '\r' | '\0')),
        "profile query must not contain control characters",
    )?;

    let (mut start_unix, mut end_unix) = (args.from_unix, args.until_unix);
    if let Some(ref exec_path) = args.execution {
        let raw = fs::read_to_string(exec_path).map_err(|e| {
            InputError(format!(
                "failed to read execution {}: {e}",
                exec_path.display()
            ))
        })?;
        let doc: Value = serde_json::from_str(&raw)
            .map_err(|e| InputError(format!("invalid execution JSON: {e}")))?;
        if start_unix.is_none() {
            start_unix = doc.pointer("/window/started_unix").and_then(|v| v.as_i64());
        }
        if end_unix.is_none() {
            end_unix = doc.pointer("/window/ended_unix").and_then(|v| v.as_i64());
        }
    }
    let now = chrono::Utc::now().timestamp();
    let until = end_unix.unwrap_or(now);
    let from = start_unix.unwrap_or(until - 300);
    require(from < until, "profile window start must be before end")?;

    let encoded_query: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("query", query)
        .append_pair("from", &from.to_string())
        .append_pair("until", &until.to_string())
        .append_pair("format", "json")
        .finish();

    let payload: Value = if let Some(ref base_url) = args.backend_url {
        let trimmed = base_url.trim_end_matches('/');
        require(
            trimmed.starts_with("http://") || trimmed.starts_with("https://"),
            "--backend-url must start with http:// or https://",
        )?;
        let full_url = format!("{trimmed}/pyroscope/render?{encoded_query}");
        let rt = tokio::runtime::Runtime::new()
            .map_err(|e| InputError(format!("failed to initialize async runtime: {e}")))?;
        let resp = rt.block_on(crate::engine::send_timed_http(
            "GET",
            &full_url,
            &[("Accept".into(), "application/json".into())],
            None,
            std::time::Duration::from_secs(15),
        ));
        if let Some(err) = resp.error {
            return Err(InputError(format!("Pyroscope request failed: {err}")));
        }
        let status = resp.status.unwrap_or(0);
        require(
            (200..=299).contains(&status),
            &format!("Pyroscope returned HTTP {status}"),
        )?;
        serde_json::from_slice(&resp.body)
            .map_err(|e| InputError(format!("invalid Pyroscope JSON response: {e}")))?
    } else {
        let kc = args.kubeconfig.as_ref().ok_or_else(|| {
            InputError("specify --input, --backend-url, or --kubeconfig for lc profile".into())
        })?;
        require(kc.is_file(), "specify an existing trusted kubeconfig file")?;
        let ns = args.profile_namespace.as_deref().ok_or_else(|| {
            InputError("--profile-namespace is required with --kubeconfig".into())
        })?;
        let svc = args
            .profile_service
            .as_deref()
            .ok_or_else(|| InputError("--profile-service is required with --kubeconfig".into()))?;
        identifier(ns)?;
        identifier(svc)?;
        let fake_collect = CollectArgs {
            kubeconfig: kc.clone(),
            context: args.context.clone(),
            environment: "profile".into(),
            namespace: ns.to_string(),
            deployment: None,
            container: None,
            days: None,
            minutes: None,
            step_seconds: None,
            diagnostics: false,
            prom_namespace: None,
            prom_service: None,
            cluster: None,
            service: None,
            qps_counter: None,
            backlog_gauge: None,
            signal_profiles: Vec::new(),
        };
        let proxy_path = format!(
            "/api/v1/namespaces/{ns}/services/http:{svc}:{}/proxy/pyroscope/render?{encoded_query}",
            args.profile_port
        );
        kubectl_get_raw(&fake_collect, &proxy_path, "Pyroscope profile")?
    };

    let (total, funcs) = parse_pyroscope_json(&payload, args.top_n)?;
    Ok(build_profile_doc(
        "pyroscope",
        if args.backend_url.is_some() {
            "direct"
        } else {
            "kube-proxy"
        },
        Some(query),
        Some(from),
        Some(until),
        total,
        &funcs,
    ))
}

/// Summarize an offline `profile.json` for `lc diagnose` and `lc report`.
pub fn summarize_profile_doc(doc: Option<&Value>) -> Option<Value> {
    let pobj = doc?.as_object()?;
    let arr = pobj.get("top_functions")?.as_array()?;
    let top_functions: Vec<Value> = arr
        .iter()
        .filter_map(|item| {
            let fname = sanitize_fn_name(item["function"].as_str()?);
            if fname.is_empty() {
                return None;
            }
            let self_pct = item["self_pct"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0);
            let cum_pct = item["cum_pct"]
                .as_f64()
                .unwrap_or(self_pct)
                .clamp(self_pct, 1.0);
            Some(json!({
                "function": fname,
                "self_pct": round4(self_pct),
                "cum_pct": round4(cum_pct),
                "samples": item["samples"].as_u64().unwrap_or(0),
            }))
        })
        .take(10)
        .collect();
    if top_functions.is_empty() {
        return None;
    }
    let dominant = top_functions.first().and_then(|f| {
        let s = f["self_pct"].as_f64().unwrap_or(0.0);
        let c = f["cum_pct"].as_f64().unwrap_or(0.0);
        if s >= 0.15 || c >= 0.25 {
            Some(f.clone())
        } else {
            None
        }
    });
    Some(json!({
        "source": pobj.get("source").cloned().unwrap_or(json!("profile")),
        "total_samples": pobj.get("total_samples").and_then(|v| v.as_u64()).unwrap_or(0),
        "dominant_hotspot": dominant,
        "top_functions": top_functions,
    }))
}

pub fn render_profile_markdown(doc: &Value) -> String {
    let mut lines = vec![
        "# LoadCompass CPU Profile Summary".to_string(),
        String::new(),
        format!(
            "- Source: `{}` (`{}`)",
            doc["source"].as_str().unwrap_or("unknown"),
            doc["backend"].as_str().unwrap_or("offline")
        ),
        format!(
            "- Total Samples: `{}`",
            doc["total_samples"].as_u64().unwrap_or(0)
        ),
        String::new(),
        "| Rank | Function | Self % | Cum % | Samples |".to_string(),
        "| --- | --- | ---: | ---: | ---: |".to_string(),
    ];
    if let Some(arr) = doc["top_functions"].as_array() {
        for (i, item) in arr.iter().enumerate() {
            let f = item["function"].as_str().unwrap_or("unknown");
            let s = item["self_pct"].as_f64().unwrap_or(0.0) * 100.0;
            let c = item["cum_pct"].as_f64().unwrap_or(0.0) * 100.0;
            let n = item["samples"].as_u64().unwrap_or(0);
            lines.push(format!(
                "| {} | `{}` | {:.1}% | {:.1}% | {} |",
                i + 1,
                f,
                s,
                c,
                n
            ));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pyroscope_flamebearer_json() {
        let doc = json!({
            "flamebearer": {
                "names": ["total", "main", "encode_json", "hash_body"],
                "levels": [
                    [0, 1000, 0, 0],
                    [0, 1000, 100, 1],
                    [0, 600, 600, 2, 0, 300, 300, 3]
                ],
                "numTicks": 1000
            }
        });
        let (total, funcs) = parse_pyroscope_json(&doc, 5).unwrap();
        assert_eq!(total, 1000);
        assert_eq!(funcs[0].function, "encode_json");
        assert_eq!(funcs[0].self_pct, 0.6);
        assert_eq!(funcs[1].function, "hash_body");
        assert_eq!(funcs[1].self_pct, 0.3);
    }

    #[test]
    fn parses_pprof_top_and_folded_stacks() {
        let pprof = "\
Showing nodes accounting for 9.20s, 92.00% of 10.00s total
      flat  flat%   sum%        cum   cum%
     4.50s 45.00% 45.00%      6.20s 62.00%  encoding/json.Marshal
     2.10s 21.00% 66.00%      2.10s 21.00%  crypto/sha256.block
";
        let (_, funcs) = parse_pprof_top_text(pprof, 5).unwrap();
        assert_eq!(funcs[0].function, "encoding/json.Marshal");
        assert_eq!(funcs[0].self_pct, 0.45);
        assert_eq!(funcs[0].cum_pct, 0.62);

        let folded = "\
main;handle_req;serde_json::to_vec 420
main;handle_req;regex::Regex::is_match 180
main;other 400
";
        let (tot, ffuncs) = parse_folded_stacks(folded, 5).unwrap();
        assert_eq!(tot, 1000);
        assert_eq!(ffuncs[0].function, "serde_json::to_vec");
        assert_eq!(ffuncs[0].self_pct, 0.42);
    }
}
