//! Built-in stdio JSON-RPC 2.0 Model Context Protocol (MCP) server (`lc mcp`).
//!
//! Strictly exposes offline / read-only analysis, plan-review, diagnosis, report,
//! comparison, and profiling tools. Remote load generation (`run` / `discover`)
//! and live cluster mutation remain excluded by design so coding agents can never
//! bypass explicit per-run human authorization.

use crate::diagnosis::{
    diagnose_run_with_options, diagnosis_markdown_lang, parse_dep_service_spec, DepServiceSpec,
    DiagnoseOptions,
};
use crate::engine::validate_runtime_param;
use crate::i18n::Lang;
use crate::observations::{
    analyze_l0, demo_data, history_from_dir, read_json, snapshot_from_dir, validate_config,
};
use crate::planning::{load_spec, review_markdown_lang, review_plan};
use crate::profiling::{parse_offline_profile, render_profile_markdown};
use crate::regression::{
    compare_diagnoses_with_mode, comparison_markdown_lang, load_diagnosis, load_metrics_optional,
    CompareMode,
};
use crate::report::{
    build_suite_summary, render_comparison_lang, render_diagnosis_lang, render_discovery_lang,
    render_l0_lang, render_suite_lang, SuiteReportOptions, SuiteScenarioInput,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

fn ensure_new_out_dir(path: &Path) -> Result<(), String> {
    if path.exists() || path.symlink_metadata().is_ok() {
        return Err("output directory already exists; choose a new path".into());
    }
    Ok(())
}

fn create_out_dir(path: &Path) -> Result<(), String> {
    ensure_new_out_dir(path)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|_| "failed to create parent output directory".to_string())?;
        }
    }
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(|_| "failed to create output directory".to_string())
}

fn write_json(path: &Path, val: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(val).map_err(|e| e.to_string())?;
    fs::write(path, format!("{text}\n")).map_err(|e| format!("write failed: {e}"))
}

fn write_text(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|e| format!("write failed: {e}"))
}

fn parse_lang(args: &Value) -> Lang {
    match args.get("lang").and_then(|v| v.as_str()) {
        Some("zh") | Some("zh-CN") | Some("zh-cn") => Lang::Zh,
        _ => Lang::En,
    }
}

fn req_path(args: &Value, key: &str) -> Result<PathBuf, String> {
    let s = args
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing required string argument '{key}'"))?;
    Ok(PathBuf::from(s))
}

fn opt_path(args: &Value, key: &str) -> Option<PathBuf> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub fn mcp_tool_definitions() -> Value {
    json!([
        {
            "name": "lc_demo",
            "description": "Generate a synthetic L0 baseline HTML report and summary.json in a new output directory.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "out": { "type": "string", "description": "New output directory path (must not exist)" },
                    "lang": { "type": "string", "enum": ["en", "zh"], "description": "Report language (default en)" }
                },
                "required": ["out"]
            }
        },
        {
            "name": "lc_observe",
            "description": "Analyze sanitized local Prometheus or PodMetricsList L0 exports offline (zero network calls).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "config": { "type": "string", "description": "Sanitized L0 config JSON file path" },
                    "data": { "type": "string", "description": "Local export directory path" },
                    "out": { "type": "string", "description": "New output directory path (must not exist)" },
                    "lang": { "type": "string", "enum": ["en", "zh"] }
                },
                "required": ["config", "data", "out"]
            }
        },
        {
            "name": "lc_plan",
            "description": "Offline safety review for L1/L2/L3 load specifications (zero network requests).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "spec": { "type": "string", "description": "Local load specification JSON file path" },
                    "out": { "type": "string", "description": "New output directory path (must not exist)" },
                    "lang": { "type": "string", "enum": ["en", "zh"] }
                },
                "required": ["spec", "out"]
            }
        },
        {
            "name": "lc_diagnose",
            "description": "Pure-offline time-window alignment, 6-layer elimination audit, bottleneck attribution, and tuning recommendations.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "execution": { "type": "string", "description": "Execution artifact execution.json path" },
                    "service": { "type": "string", "description": "Optional L0 service summary.json path" },
                    "dependencies": { "type": "string", "description": "Optional sanitized dependency JSON path" },
                    "dep_services": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional dependency L0 specs in NAME[:KIND][:MODE]=PATH format"
                    },
                    "criteria": { "type": "string", "description": "Optional acceptance criteria JSON path" },
                    "traces": { "type": "string", "description": "Optional traces.json path from `lc traces`" },
                    "profile": { "type": "string", "description": "Optional offline CPU profile (profile.json, Pyroscope JSON, pprof -top, or folded stacks)" },
                    "params": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional sanitized KEY=VALUE experiment parameters"
                    },
                    "out": { "type": "string", "description": "New output directory path (must not exist)" },
                    "lang": { "type": "string", "enum": ["en", "zh"] }
                },
                "required": ["execution", "out"]
            }
        },
        {
            "name": "lc_report",
            "description": "Render a self-contained zero-JS offline HTML report from diagnosis.json (single or multi-scenario executive suite) or discovery.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "diagnosis": { "type": "string", "description": "Offline diagnosis.json path (mutually exclusive with discovery)" },
                    "diagnoses": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "List of diagnosis.json paths (optionally prefixed with `Label=path`) to aggregate into an executive summary report"
                    },
                    "discovery": { "type": "string", "description": "Offline discovery.json path (mutually exclusive with diagnosis)" },
                    "metrics": { "type": "string", "description": "Optional metrics.json path (with diagnosis)" },
                    "title": { "type": "string", "description": "Optional custom executive summary heading" },
                    "prod_replicas": { "type": "integer", "description": "Optional production replica count for linear capacity reference" },
                    "user_rpm": { "type": "number", "description": "Optional active operations per user per minute for concurrent user estimation" },
                    "out": { "type": "string", "description": "New output directory path (must not exist)" },
                    "lang": { "type": "string", "enum": ["en", "zh"] }
                },
                "required": ["out"]
            }
        },
        {
            "name": "lc_compare",
            "description": "Run the 6-dimension comparability gate for regression checks (`regression`) or multi-replica horizontal scaling audits (`scaling`).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "baseline": { "type": "string", "description": "Baseline diagnosis.json path" },
                    "candidate": { "type": "string", "description": "Candidate diagnosis.json path" },
                    "baseline_meta": { "type": "string", "description": "Optional baseline metadata JSON path" },
                    "candidate_meta": { "type": "string", "description": "Optional candidate metadata JSON path" },
                    "criteria": { "type": "string", "description": "Optional regression criteria JSON path" },
                    "allow_unverified_scale": { "type": "boolean", "description": "Downgrade missing data_scale on both sides to caveat" },
                    "mode": { "type": "string", "enum": ["regression", "scaling"], "description": "Comparison mode (default regression)" },
                    "out": { "type": "string", "description": "New output directory path (must not exist)" },
                    "lang": { "type": "string", "enum": ["en", "zh"] }
                },
                "required": ["baseline", "candidate", "out"]
            }
        },
        {
            "name": "lc_profile",
            "description": "Parse an offline CPU profile (Pyroscope JSON, pprof -top text, folded stacks, or profile.json) into normalized top hot functions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": { "type": "string", "description": "Local profile file path" },
                    "top": { "type": "integer", "description": "Number of top hot functions (1-50, default 15)" },
                    "out": { "type": "string", "description": "New output directory path (must not exist)" }
                },
                "required": ["input", "out"]
            }
        }
    ])
}

fn call_tool(name: &str, args: &Value) -> Result<Value, String> {
    let lang = parse_lang(args);
    match name {
        "lc_demo" => {
            let out = req_path(args, "out")?;
            let (mut cfg, data) = demo_data();
            validate_config(&mut cfg).map_err(|e| e.to_string())?;
            let summary = analyze_l0(&cfg, &data);
            let html = render_l0_lang(&summary, lang);
            create_out_dir(&out)?;
            write_json(&out.join("summary.json"), &summary)?;
            write_text(&out.join("report.html"), &html)?;
            Ok(json!({
                "status": "ok",
                "source": summary["source"],
                "summary_path": out.join("summary.json"),
                "report_path": out.join("report.html"),
            }))
        }
        "lc_observe" => {
            let cfg_path = req_path(args, "config")?;
            let data_dir = req_path(args, "data")?;
            let out = req_path(args, "out")?;
            let mut cfg = read_json(&cfg_path).map_err(|e| e.to_string())?;
            validate_config(&mut cfg).map_err(|e| e.to_string())?;
            let raw = if data_dir.join("cpu.json").is_file() {
                history_from_dir(&cfg, &data_dir).map_err(|e| e.to_string())?
            } else {
                snapshot_from_dir(&cfg, &data_dir).map_err(|e| e.to_string())?
            };
            let summary = analyze_l0(&cfg, &raw);
            let html = render_l0_lang(&summary, lang);
            create_out_dir(&out)?;
            write_json(&out.join("summary.json"), &summary)?;
            write_text(&out.join("report.html"), &html)?;
            Ok(json!({
                "status": "ok",
                "source": summary["source"],
                "target": summary["target"],
                "gaps": summary["gaps"],
                "summary_path": out.join("summary.json"),
                "report_path": out.join("report.html"),
            }))
        }
        "lc_plan" => {
            let spec_path = req_path(args, "spec")?;
            let out = req_path(args, "out")?;
            let raw_spec = load_spec(&spec_path).map_err(|e| e.to_string())?;
            let plan = review_plan(&raw_spec).map_err(|e| e.to_string())?;
            let md = format!("{}\n", review_markdown_lang(&plan, lang));
            create_out_dir(&out)?;
            write_json(&out.join("plan.json"), &plan)?;
            write_text(&out.join("review.md"), &md)?;
            Ok(json!({
                "status": plan["status"],
                "level": plan["level"],
                "blocking_findings": plan["blocking_findings"],
                "plan_path": out.join("plan.json"),
                "review_path": out.join("review.md"),
            }))
        }
        "lc_diagnose" => {
            let exec_path = req_path(args, "execution")?;
            let out = req_path(args, "out")?;
            let svc_path = opt_path(args, "service");
            let dep_path = opt_path(args, "dependencies");
            let crit_path = opt_path(args, "criteria");
            let traces_path = opt_path(args, "traces");
            let profile_path = opt_path(args, "profile");
            let mut dep_services: Vec<DepServiceSpec> = Vec::new();
            if let Some(arr) = args.get("dep_services").and_then(|v| v.as_array()) {
                for item in arr {
                    let s = item
                        .as_str()
                        .ok_or_else(|| "dep_services items must be strings".to_string())?;
                    dep_services.push(parse_dep_service_spec(s)?);
                }
            }
            let mut runtime_params: BTreeMap<String, String> = BTreeMap::new();
            if let Some(arr) = args.get("params").and_then(|v| v.as_array()) {
                for item in arr {
                    let s = item
                        .as_str()
                        .ok_or_else(|| "params items must be KEY=VALUE strings".to_string())?;
                    let (k, v) = validate_runtime_param(s)?;
                    runtime_params.insert(k, v);
                }
            }
            let opts = DiagnoseOptions {
                service_path: svc_path.as_deref(),
                dependencies_path: dep_path.as_deref(),
                dep_services: &dep_services,
                criteria_path: crit_path.as_deref(),
                traces_path: traces_path.as_deref(),
                profile_path: profile_path.as_deref(),
                runtime_params: &runtime_params,
                lang,
            };
            let diag = diagnose_run_with_options(&exec_path, &opts).map_err(|e| e.to_string())?;
            let md = format!("{}\n", diagnosis_markdown_lang(&diag, lang));
            create_out_dir(&out)?;
            write_json(&out.join("diagnosis.json"), &diag)?;
            write_text(&out.join("diagnosis.md"), &md)?;
            Ok(json!({
                "verdict": diag["verdict"],
                "level": diag["level"],
                "hypotheses": diag["hypotheses"],
                "diagnosis_path": out.join("diagnosis.json"),
                "markdown_path": out.join("diagnosis.md"),
            }))
        }
        "lc_report" => {
            let out = req_path(args, "out")?;
            let diag_path = opt_path(args, "diagnosis");
            let diagnoses_list: Vec<String> = args
                .get("diagnoses")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let disc_path = opt_path(args, "discovery");
            let metrics_path = opt_path(args, "metrics");
            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let prod_replicas = args
                .get("prod_replicas")
                .and_then(|v| v.as_u64())
                .and_then(|v| u32::try_from(v).ok());
            let user_rpm = args.get("user_rpm").and_then(|v| v.as_f64());
            if prod_replicas == Some(0) {
                return Err("prod_replicas must be greater than zero".into());
            }
            if user_rpm.is_some_and(|v| !v.is_finite() || v <= 0.0) {
                return Err("user_rpm must be a positive finite number".into());
            }
            if !diagnoses_list.is_empty() {
                if diag_path.is_some() || disc_path.is_some() {
                    return Err(
                        "specify only one of 'diagnoses', 'diagnosis', or 'discovery'".into(),
                    );
                }
                let mut loaded = Vec::with_capacity(diagnoses_list.len());
                for raw in &diagnoses_list {
                    let (label, path) = crate::cli::parse_labeled_diag_spec(raw);
                    let diag = load_diagnosis(&path).map_err(|e| e.to_string())?;
                    loaded.push((label, diag));
                }
                let inputs: Vec<SuiteScenarioInput<'_>> = loaded
                    .iter()
                    .map(|(label, diag)| SuiteScenarioInput {
                        label: label.clone(),
                        diagnosis: diag,
                    })
                    .collect();
                let opts = SuiteReportOptions {
                    title,
                    prod_replicas,
                    user_rpm,
                };
                let summary = build_suite_summary(&inputs, &opts);
                let html = render_suite_lang(&inputs, &opts, lang);
                create_out_dir(&out)?;
                write_json(&out.join("suite.json"), &summary)?;
                write_text(&out.join("report.html"), &html)?;
                return Ok(json!({
                    "status": summary["status"],
                    "suite_path": out.join("suite.json"),
                    "report_path": out.join("report.html"),
                }));
            }
            match (diag_path, disc_path) {
                (Some(_), Some(_)) => {
                    Err("specify either 'diagnosis' or 'discovery', not both".into())
                }
                (None, None) => Err("specify either 'diagnosis' or 'discovery'".into()),
                (None, Some(dp)) => {
                    let disc = read_json(&dp).map_err(|e| e.to_string())?;
                    if disc["schema"].as_i64() != Some(1)
                        || disc["kind"].as_str() != Some("discovery")
                        || !disc["tiers"].is_array()
                    {
                        return Err("invalid discovery.json input".into());
                    }
                    let html = render_discovery_lang(&disc, lang);
                    create_out_dir(&out)?;
                    write_json(&out.join("discovery.json"), &disc)?;
                    write_text(&out.join("report.html"), &html)?;
                    Ok(json!({
                        "status": disc["status"],
                        "report_path": out.join("report.html"),
                    }))
                }
                (Some(dp), None) => {
                    let diag = load_diagnosis(&dp).map_err(|e| e.to_string())?;
                    let metrics_doc = match metrics_path {
                        Some(mp) => Some(load_metrics_optional(&mp).map_err(|e| e.to_string())?),
                        None => None,
                    };
                    if let Some(m) = &metrics_doc {
                        if !diag["run"].is_null() && !m["run"].is_null() && m["run"] != diag["run"]
                        {
                            return Err("mismatched run ID between diagnosis and metrics".into());
                        }
                    }
                    let html = render_diagnosis_lang(&diag, metrics_doc.as_ref(), lang);
                    create_out_dir(&out)?;
                    write_json(&out.join("diagnosis.json"), &diag)?;
                    write_text(&out.join("report.html"), &html)?;
                    Ok(json!({
                        "verdict": diag["verdict"],
                        "report_path": out.join("report.html"),
                    }))
                }
            }
        }
        "lc_compare" => {
            let baseline = req_path(args, "baseline")?;
            let candidate = req_path(args, "candidate")?;
            let out = req_path(args, "out")?;
            let b_meta = opt_path(args, "baseline_meta");
            let c_meta = opt_path(args, "candidate_meta");
            let crit = opt_path(args, "criteria");
            let allow_unverified = args
                .get("allow_unverified_scale")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mode = match args.get("mode").and_then(|v| v.as_str()) {
                Some("scaling") => CompareMode::Scaling,
                Some("regression") | None => CompareMode::Regression,
                Some(other) => {
                    return Err(format!(
                        "unsupported mode '{other}'; expected 'regression' or 'scaling'"
                    ))
                }
            };
            let cmp = compare_diagnoses_with_mode(
                &baseline,
                &candidate,
                b_meta.as_deref(),
                c_meta.as_deref(),
                crit.as_deref(),
                allow_unverified,
                mode,
                lang,
            )
            .map_err(|e| e.to_string())?;
            let md = format!("{}\n", comparison_markdown_lang(&cmp, lang));
            let html = render_comparison_lang(&cmp, lang);
            create_out_dir(&out)?;
            write_json(&out.join("comparison.json"), &cmp)?;
            write_text(&out.join("comparison.md"), &md)?;
            write_text(&out.join("report.html"), &html)?;
            Ok(json!({
                "verdict": cmp["verdict"],
                "comparable": cmp["comparability"]["comparable"],
                "scaling_audit": cmp["scaling_audit"],
                "regressions": cmp["regressions"],
                "comparison_path": out.join("comparison.json"),
                "markdown_path": out.join("comparison.md"),
                "report_path": out.join("report.html"),
            }))
        }
        "lc_profile" => {
            let input = req_path(args, "input")?;
            let out = req_path(args, "out")?;
            let top = args
                .get("top")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).clamp(1, 50))
                .unwrap_or(15);
            let doc = parse_offline_profile(&input, top).map_err(|e| e.to_string())?;
            let md = render_profile_markdown(&doc);
            create_out_dir(&out)?;
            write_json(&out.join("profile.json"), &doc)?;
            write_text(&out.join("profile.md"), &md)?;
            Ok(json!({
                "source": doc["source"],
                "total_samples": doc["total_samples"],
                "top_functions": doc["top_functions"],
                "profile_path": out.join("profile.json"),
                "markdown_path": out.join("profile.md"),
            }))
        }
        other => Err(format!("unknown tool '{other}'")),
    }
}

/// Handle a single JSON-RPC 2.0 MCP message. Returns `None` for notifications (no `id`).
pub fn handle_mcp_request(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let Some(method) = req.get("method").and_then(|v| v.as_str()) else {
        return id.map(|req_id| {
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": { "code": -32600, "message": "Invalid Request: missing method" }
            })
        });
    };

    // JSON-RPC 2.0 notifications omit `id` and expect no response.
    let req_id = id?;

    let response = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "load-compass",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }
        }),
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "tools": mcp_tool_definitions(),
            }
        }),
        "tools/call" => {
            let params = req.get("params").unwrap_or(&Value::Null);
            let Some(tool_name) = params.get("name").and_then(|v| v.as_str()) else {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": { "code": -32602, "message": "Invalid params: missing tool name" }
                }));
            };
            let tool_args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call_tool(tool_name, &tool_args) {
                Ok(payload) => {
                    let text = serde_json::to_string_pretty(&payload).unwrap_or_default();
                    json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": {
                            "content": [{ "type": "text", "text": text }],
                            "isError": false,
                        }
                    })
                }
                Err(err_msg) => json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {
                        "content": [{ "type": "text", "text": err_msg }],
                        "isError": true,
                    }
                }),
            }
        }
        other => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": { "code": -32601, "message": format!("Method not found: {other}") }
        }),
    };
    Some(response)
}

/// Serve newline-delimited JSON-RPC 2.0 MCP requests over arbitrary `BufRead` / `Write`.
pub fn serve_mcp_io<R: BufRead, W: Write>(reader: R, writer: &mut W) -> io::Result<()> {
    for line_res in reader.lines() {
        let line = line_res?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_mcp_request(&req),
            Err(_) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": "Parse error: invalid JSON" }
            })),
        };
        if let Some(resp) = reply {
            let out_line = serde_json::to_string(&resp)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            writeln!(writer, "{out_line}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

/// Run the stdio MCP server (`lc mcp`) until stdin reaches EOF.
pub fn serve_mcp_stdio() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    serve_mcp_io(stdin.lock(), &mut out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_initialize_list_and_notification_semantics() {
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"unknown/method\"}\n",
        );
        let mut out_buf: Vec<u8> = Vec::new();
        serve_mcp_io(io::Cursor::new(input), &mut out_buf).unwrap();
        let lines: Vec<Value> = String::from_utf8(out_buf)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        // Notification must NOT emit a response => 4 responses total
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0]["id"], 1);
        assert_eq!(lines[0]["result"]["serverInfo"]["name"], "load-compass");
        assert_eq!(lines[1]["id"], 2);
        assert_eq!(lines[2]["id"], 3);
        let tools = lines[2]["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 7);
        assert!(tools.iter().any(|t| t["name"] == "lc_plan"));
        assert!(tools.iter().any(|t| t["name"] == "lc_diagnose"));
        assert!(tools.iter().any(|t| t["name"] == "lc_compare"));
        // Safety check: remote load generators must NOT be exposed in MCP
        assert!(!tools.iter().any(|t| t["name"] == "lc_run"));
        assert_eq!(lines[3]["error"]["code"], -32601);
    }
}
