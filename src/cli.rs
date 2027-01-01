//! Command-line interface for LoadCompass (`lc` / `loadcompass`).

use crate::cluster::{self, CollectArgs};
use crate::diagnosis::{
    diagnose_run_with_options, diagnosis_markdown_lang, parse_dep_service_spec, DepServiceSpec,
    DiagnoseOptions,
};
use crate::discover::{
    discovery_markdown_lang, parse_rates_csv, run_discovery, validate_discover_limits,
    validate_telemetry_url, DiscoverConfig,
};
use crate::engine::{
    apply_shard_to_execution, collect_runtime_params, load_execution_plan,
    load_execution_plan_for_shard, load_execution_plan_with_guard_mode, required_env_headers,
    run_execution, validate_runtime_param, RunPolicy, ServerBackpressureGuard,
    ServerTelemetrySource,
};
use crate::i18n::{resolve_lang, Lang};
use crate::merge::{merge_shards, parse_shard_spec, validate_run_group, ShardSpec};
use crate::observations::{
    analyze_l0, demo_data, history_from_dir, read_json, snapshot_from_dir, validate_config,
};
use crate::planning::{load_spec, review_markdown_lang, review_plan};
use crate::regression::{
    compare_diagnoses_with_mode, comparison_markdown_lang, load_diagnosis, load_metrics_optional,
    CompareMode,
};
use crate::report::{
    build_suite_summary, render_comparison_lang, render_diagnosis_lang, render_discovery_lang,
    render_l0_lang, render_suite_lang, SuiteReportOptions, SuiteScenarioInput, BRAND,
};
use crate::tracing::{collect_traces, traces_markdown_lang, TraceBackend, TraceCollectArgs};
use clap::{Args, Parser, Subcommand};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use url::Url;
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;

#[derive(Parser, Debug)]
#[command(
    name = "lc",
    version,
    about = "LoadCompass · Stateless HTTP/1.1, HTTP/2, HTTP/3, gRPC, SSE, and WebSocket load engine, multi-stack baselines, sharded merge, and 6-layer L0-L3 diagnosis"
)]
struct Cli {
    /// Report and output language (en or zh; overrides LC_LANG and OS/shell locale auto-detection)
    #[arg(long, global = true, value_enum)]
    lang: Option<Lang>,

    /// Suppress live terminal progress output on stderr
    #[arg(short = 'q', long, global = true)]
    quiet: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Args, Debug)]
struct CollectCmdArgs {
    /// Trusted kubeconfig file path
    #[arg(long)]
    kubeconfig: PathBuf,
    /// Optional kubeconfig context name
    #[arg(long)]
    context: Option<String>,
    /// Environment alias (sanitized short identifier)
    #[arg(long)]
    environment: String,
    /// Target Kubernetes namespace
    #[arg(long)]
    namespace: String,
    /// Target Deployment name (optional if unique in namespace)
    #[arg(long)]
    deployment: Option<String>,
    /// Target container name (optional if single-container Pod)
    #[arg(long)]
    container: Option<String>,
    /// Historical range in days (1-30)
    #[arg(long)]
    days: Option<i64>,
    /// Short-window historical range in minutes (2-120)
    #[arg(long)]
    minutes: Option<i64>,
    /// Step interval in seconds for short-window history (5-300; requires --minutes)
    #[arg(long = "step-seconds")]
    step_seconds: Option<i64>,
    /// Collect backend diagnostic series (CFS throttling, packet drops, host CPU, JVM/HikariCP, HTTP endpoint shares)
    #[arg(long)]
    diagnostics: bool,
    /// Namespace hosting Prometheus Service
    #[arg(long = "prom-namespace")]
    prom_namespace: Option<String>,
    /// Explicit Prometheus Service name
    #[arg(long = "prom-service")]
    prom_service: Option<String>,
    /// Cluster label filter for multi-cluster Prometheus
    #[arg(long)]
    cluster: Option<String>,
    /// Service label filter for optional business metrics
    #[arg(long)]
    service: Option<String>,
    /// Request rate counter metric name
    #[arg(long = "qps-counter")]
    qps_counter: Option<String>,
    /// Backlog gauge metric name
    #[arg(long = "backlog-gauge")]
    backlog_gauge: Option<String>,
    /// Repeatable declarative JSON signal profile (kind: middleware | runtime | gateway)
    #[arg(long = "signal-profile")]
    signal_profiles: Vec<PathBuf>,
    /// New output directory (refuses existing paths)
    #[arg(long)]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct QuickCmdArgs {
    /// Target URL (http://, https://, ws://, or wss://; loopback only by default, no credentials)
    #[arg(
        value_name = "URL",
        required_unless_present = "url_flag",
        conflicts_with = "url_flag"
    )]
    url_pos: Option<String>,
    /// Target URL (named-flag alias for positional <URL>)
    #[arg(long = "url", value_name = "URL")]
    url_flag: Option<String>,
    /// Read-only HTTP method (GET or HEAD, default: GET)
    #[arg(long, default_value = "GET")]
    method: String,
    /// Transport protocol (http1, http2, http3, sse, or websocket; http3 requires https://)
    #[arg(short = 'p', long, default_value = "http1")]
    protocol: String,
    /// Optional custom PEM root CA certificate file for non-prod/self-signed HTTPS, HTTP/3, or WSS endpoints
    #[arg(long = "ca-cert")]
    ca_cert: Option<PathBuf>,
    /// Target arrival rate in requests per second (default: 10)
    #[arg(short = 'r', long, default_value_t = 10)]
    rate: i64,
    /// Duration in seconds (default: 10)
    #[arg(short = 'd', long, default_value_t = 10)]
    duration: i64,
    /// Optional max concurrency override
    #[arg(short = 'c', long = "max-concurrency")]
    max_concurrency: Option<i64>,
    /// Expected HTTP status code (default: 200)
    #[arg(long = "expect-status", default_value_t = 200)]
    expect_status: i64,
    /// Optional substring expected in response body
    #[arg(long = "expect-contains")]
    expect_contains: Option<String>,
    /// Optional JSON root path for type assertion (e.g. $.items; requires --expect-json-type)
    #[arg(long = "expect-json-path")]
    expect_json_path: Option<String>,
    /// Optional JSON type for --expect-json-path (array, object, string, number, boolean, null)
    #[arg(long = "expect-json-type")]
    expect_json_type: Option<String>,
    /// Runtime auth/header mapping from LC_* env var (repeatable HEADER=LC_ENV_VAR)
    #[arg(long = "header-from-env", value_parser = parse_header_env_pair)]
    headers_from_env: Vec<(String, String)>,
    /// Explicitly authorized non-production host (must exactly match --url host)
    #[arg(long = "allow-remote-host")]
    allow_remote_host: Option<String>,
    /// Sanitized target service alias (defaults to sanitized host)
    #[arg(long)]
    service: Option<String>,
    /// Sanitized non-production environment alias (default: quick-lab)
    #[arg(long, default_value = "quick-lab")]
    environment: String,
    /// Stop early when cumulative HTTP failure ratio exceeds this threshold (default: 0.05)
    #[arg(long = "max-error-rate", default_value_t = 0.05, value_parser = parse_guard_rate)]
    max_error_rate: f64,
    /// Stop early when no HTTP metrics arrive for this many seconds (default: 10.0)
    #[arg(long = "max-stale-seconds", default_value_t = 10.0, value_parser = parse_guard_seconds)]
    max_stale_seconds: f64,
    /// Optional P95 latency stop guard in milliseconds
    #[arg(long = "max-p95-latency-ms", value_parser = parse_guard_seconds)]
    max_p95_latency_ms: Option<f64>,
    /// Stop early when this local file exists
    #[arg(long = "stop-file")]
    stop_file: Option<PathBuf>,
    /// Validate generated plan without sending traffic
    #[arg(long = "dry-run")]
    dry_run: bool,
    /// Disable HTTP/1.1 Keep-Alive connection pooling
    #[arg(long = "no-keepalive")]
    no_keepalive: bool,
    /// Disable automatic W3C traceparent header injection
    #[arg(long = "no-trace-w3c")]
    no_trace_w3c: bool,
    /// Enable automatic steady-state convergence warmup before measurement (excluded from steady metrics)
    #[arg(long)]
    warmup: bool,
    /// Optional new output directory to persist plan.json, execution.json, and metrics.json (omit for terminal-only output)
    #[arg(short = 'o', long)]
    out: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct RunCmdArgs {
    /// Reviewed L1/L2/L3 plan.json
    #[arg(long)]
    plan: PathBuf,
    /// Scenario name to execute
    #[arg(long)]
    scenario: String,
    /// Target origin URL (loopback only by default)
    #[arg(long = "base-url")]
    base_url: String,
    /// Explicitly authorized non-production host (must exactly match --base-url host; requires stop guards)
    #[arg(long = "allow-remote-host")]
    allow_remote_host: Option<String>,
    /// Validate execution config without sending traffic
    #[arg(long = "dry-run")]
    dry_run: bool,
    /// Stop early when cumulative HTTP failure ratio exceeds this threshold (0..1)
    #[arg(long = "max-error-rate", value_parser = parse_guard_rate)]
    max_error_rate: Option<f64>,
    /// Stop early when no HTTP metrics arrive for this many seconds
    #[arg(long = "max-stale-seconds", value_parser = parse_guard_seconds)]
    max_stale_seconds: Option<f64>,
    /// Stop early when recent P95 latency (min 20 samples) exceeds this millisecond threshold
    #[arg(long = "max-p95-latency-ms", value_parser = parse_guard_seconds)]
    max_p95_latency_ms: Option<f64>,
    /// Stop early when L2/L3 async terminal failure ratio exceeds this threshold (0..1)
    #[arg(long = "max-terminal-failure-rate", value_parser = parse_guard_rate)]
    max_terminal_failure_rate: Option<f64>,
    /// Stop early when this local file exists
    #[arg(long = "stop-file")]
    stop_file: Option<PathBuf>,
    /// Guard polling interval in seconds (default: 1.0)
    #[arg(long = "poll-interval", default_value_t = 1.0, value_parser = parse_guard_seconds)]
    poll_interval: f64,
    /// Disable HTTP/1.1 Keep-Alive connection pooling (open a fresh TCP/TLS connection per request)
    #[arg(long = "no-keepalive")]
    no_keepalive: bool,
    /// Disable automatic W3C traceparent header injection and slow trace_id capture
    #[arg(long = "no-trace-w3c")]
    no_trace_w3c: bool,
    /// Optional sanitized experiment parameters (repeatable KEY=VALUE, e.g. --param worker_capacity=12)
    #[arg(long = "param", value_parser = validate_runtime_param)]
    params: Vec<(String, String)>,
    /// Stateless worker shard slice in 1-indexed INDEX/TOTAL format (e.g. 1/4) for horizontal scaling
    #[arg(long, value_parser = parse_shard_spec)]
    shard: Option<ShardSpec>,
    /// Optional sanitized shared run-group identifier across sibling shards (requires --shard)
    #[arg(long = "run-group", value_parser = validate_run_group)]
    run_group: Option<String>,
    /// Optional custom PEM root CA certificate file for non-prod/self-signed HTTPS or HTTP/3 endpoints
    #[arg(long = "ca-cert")]
    ca_cert: Option<PathBuf>,
    /// Enable automatic steady-state convergence warmup before measurement (incompatible with --shard or phases)
    #[arg(long)]
    warmup: bool,
    /// New output directory (refuses existing paths)
    #[arg(long)]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct MergeCmdArgs {
    /// Shard output directories or execution.json files to merge (repeatable, requires all 1..=N shards)
    #[arg(long = "input", required = true)]
    inputs: Vec<PathBuf>,
    /// Allow merging shards whose wall-clock execution windows do not overlap (for offline replay only)
    #[arg(long = "allow-non-overlapping")]
    allow_non_overlapping: bool,
    /// New output directory (refuses existing paths)
    #[arg(long)]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct DiscoverCmdArgs {
    /// Reviewed L1/L2/L3 plan.json
    #[arg(long)]
    plan: PathBuf,
    /// Scenario name to step
    #[arg(long)]
    scenario: String,
    /// Target origin URL (loopback only by default)
    #[arg(long = "base-url")]
    base_url: String,
    /// Explicitly authorized non-production host (must exactly match --base-url host; requires stop guards)
    #[arg(long = "allow-remote-host")]
    allow_remote_host: Option<String>,
    /// Comma-separated strictly ascending arrival rates in iterations/sec (e.g. 50,100,160,220)
    #[arg(long)]
    rates: String,
    /// Optional per-tier duration override in seconds (1-600)
    #[arg(long = "step-duration")]
    step_duration: Option<i64>,
    /// Optional per-tier max concurrency override (1-1000)
    #[arg(long = "max-concurrency")]
    max_concurrency: Option<i64>,
    /// Cooldown duration between tiers in seconds (default: 2.0)
    #[arg(long = "cooldown-seconds", default_value_t = 2.0, value_parser = parse_non_negative_seconds)]
    cooldown_seconds: f64,
    /// Validate stepped schedule and guards without sending traffic
    #[arg(long = "dry-run")]
    dry_run: bool,
    /// Stop early when cumulative HTTP failure ratio exceeds this threshold (0..1)
    #[arg(long = "max-error-rate", value_parser = parse_guard_rate)]
    max_error_rate: Option<f64>,
    /// Stop early when no HTTP metrics arrive for this many seconds
    #[arg(long = "max-stale-seconds", value_parser = parse_guard_seconds)]
    max_stale_seconds: Option<f64>,
    /// Stop early when recent P95 latency (min 20 samples) exceeds this millisecond threshold
    #[arg(long = "max-p95-latency-ms", value_parser = parse_guard_seconds)]
    max_p95_latency_ms: Option<f64>,
    /// Stop early when L2/L3 async terminal failure ratio exceeds this threshold (0..1)
    #[arg(long = "max-terminal-failure-rate", value_parser = parse_guard_rate)]
    max_terminal_failure_rate: Option<f64>,
    /// Live server backpressure guard: stop early when host node CPU utilization reaches this ratio (0..1, e.g. 0.85)
    #[arg(long = "max-host-cpu-ratio", value_parser = parse_guard_rate)]
    max_host_cpu_ratio: Option<f64>,
    /// Live server backpressure guard: stop early when target Pod memory ratio reaches this ratio (0..1, e.g. 0.80)
    #[arg(long = "max-pod-memory-ratio", value_parser = parse_guard_rate)]
    max_pod_memory_ratio: Option<f64>,
    /// Direct Prometheus HTTP/HTTPS origin for live backpressure telemetry (alternative to --kubeconfig)
    #[arg(long = "telemetry-url", value_parser = validate_telemetry_url)]
    telemetry_url: Option<String>,
    /// Trusted kubeconfig file path for read-only Prometheus live backpressure telemetry via K8s Service Proxy
    #[arg(long)]
    kubeconfig: Option<PathBuf>,
    /// Optional kubeconfig context name
    #[arg(long)]
    context: Option<String>,
    /// Target Kubernetes namespace (for live Pod/node telemetry)
    #[arg(long)]
    namespace: Option<String>,
    /// Target Deployment name (optional if unique in namespace)
    #[arg(long)]
    deployment: Option<String>,
    /// Target container name (optional if auto-filterable)
    #[arg(long)]
    container: Option<String>,
    /// Namespace hosting Prometheus Service
    #[arg(long = "prom-namespace")]
    prom_namespace: Option<String>,
    /// Explicit Prometheus Service name
    #[arg(long = "prom-service")]
    prom_service: Option<String>,
    /// Cluster label filter for multi-cluster Prometheus
    #[arg(long)]
    cluster: Option<String>,
    /// Stop early when this local file exists
    #[arg(long = "stop-file")]
    stop_file: Option<PathBuf>,
    /// Guard polling interval in seconds (default: 1.0)
    #[arg(long = "poll-interval", default_value_t = 1.0, value_parser = parse_guard_seconds)]
    poll_interval: f64,
    /// Disable HTTP/1.1 Keep-Alive connection pooling
    #[arg(long = "no-keepalive")]
    no_keepalive: bool,
    /// Disable automatic W3C traceparent header injection
    #[arg(long = "no-trace-w3c")]
    no_trace_w3c: bool,
    /// Optional sanitized experiment parameters (repeatable KEY=VALUE)
    #[arg(long = "param", value_parser = validate_runtime_param)]
    params: Vec<(String, String)>,
    /// Optional custom PEM root CA certificate file for non-prod/self-signed HTTPS or HTTP/3 endpoints
    #[arg(long = "ca-cert")]
    ca_cert: Option<PathBuf>,
    /// New output directory (refuses existing paths)
    #[arg(long)]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct TracesCmdArgs {
    /// Execution artifact execution.json containing W3C slow_traces
    #[arg(long)]
    execution: PathBuf,
    /// Trusted kubeconfig file path (queries tracing Service via K8s API Service Proxy)
    #[arg(long)]
    kubeconfig: Option<PathBuf>,
    /// Optional kubeconfig context name
    #[arg(long)]
    context: Option<String>,
    /// Kubernetes namespace hosting the tracing Service (e.g. monitoring)
    #[arg(long = "trace-namespace")]
    trace_namespace: Option<String>,
    /// Kubernetes Service name of the tracing backend (e.g. tempo, jaeger-query)
    #[arg(long = "trace-service")]
    trace_service: Option<String>,
    /// Explicit Service port override (auto-detects 3200, 16686, 9411, or 80 if omitted)
    #[arg(long = "trace-port")]
    trace_port: Option<u16>,
    /// Direct HTTP/HTTPS tracing backend URL (alternative to --kubeconfig proxy)
    #[arg(long = "backend-url")]
    backend_url: Option<String>,
    /// Tracing backend protocol (auto, tempo, jaeger, zipkin)
    #[arg(long, value_enum, default_value_t = TraceBackend::Auto)]
    backend: TraceBackend,
    /// Maximum number of slowest traces to query (1-30, default 10)
    #[arg(long, default_value_t = 10)]
    limit: usize,
    /// New output directory (refuses existing paths)
    #[arg(long)]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct ProfileCmdArgs {
    /// Offline profile artifact (Pyroscope JSON, `pprof -top` text, folded stacks, or profile.json)
    #[arg(long)]
    input: Option<PathBuf>,
    /// Optional execution.json to auto-align Pyroscope query timestamps
    #[arg(long)]
    execution: Option<PathBuf>,
    /// Direct Pyroscope HTTP/HTTPS URL (works on bare-metal, VM, Docker, or K8s)
    #[arg(long = "backend-url")]
    backend_url: Option<String>,
    /// Trusted kubeconfig file for read-only Pyroscope K8s Service Proxy queries
    #[arg(long)]
    kubeconfig: Option<PathBuf>,
    /// Optional kubeconfig context name
    #[arg(long)]
    context: Option<String>,
    /// Namespace hosting Pyroscope Service (when using --kubeconfig)
    #[arg(long = "profile-namespace")]
    profile_namespace: Option<String>,
    /// Pyroscope Service name (when using --kubeconfig)
    #[arg(long = "profile-service")]
    profile_service: Option<String>,
    /// Pyroscope Service HTTP port (default 4040)
    #[arg(long = "profile-port", default_value_t = 4040)]
    profile_port: u16,
    /// Pyroscope query string (e.g. `process_cpu:cpu:nanoseconds:cpu:nanoseconds{service_name="api"}`)
    #[arg(long)]
    query: Option<String>,
    /// Optional query window start Unix timestamp (seconds)
    #[arg(long = "from-unix")]
    from_unix: Option<i64>,
    /// Optional query window end Unix timestamp (seconds)
    #[arg(long = "until-unix")]
    until_unix: Option<i64>,
    /// Number of top hot functions to retain (1-50, default 15)
    #[arg(long, default_value_t = 15)]
    top: usize,
    /// New output directory (refuses existing paths)
    #[arg(long)]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct DiagnoseCmdArgs {
    /// Execution artifact execution.json
    #[arg(long)]
    execution: PathBuf,
    /// Optional L0 service summary.json
    #[arg(long)]
    service: Option<PathBuf>,
    /// Optional sanitized dependency time-series JSON
    #[arg(long)]
    dependencies: Option<PathBuf>,
    /// Optional L0 summary.json of a real or mock dependency Pod (repeatable NAME[:KIND][:MODE]=PATH, e.g. --dep-service mysql:db=mysql-summary.json --dep-service wiremock:mock=wiremock-summary.json)
    #[arg(long = "dep-service", value_parser = parse_dep_service_spec)]
    dep_services: Vec<DepServiceSpec>,
    /// Optional acceptance criteria JSON
    #[arg(long)]
    criteria: Option<PathBuf>,
    /// Optional collected traces.json from `lc traces` (for SQL / downstream RPC span attribution)
    #[arg(long)]
    traces: Option<PathBuf>,
    /// Optional read-only CPU profile.json from `lc profile` (attaches hot functions when app CPU dominates)
    #[arg(long)]
    profile: Option<PathBuf>,
    /// Optional sanitized experiment parameters (repeatable KEY=VALUE; merges with execution.json)
    #[arg(long = "param", value_parser = validate_runtime_param)]
    params: Vec<(String, String)>,
    /// New output directory (refuses existing paths)
    #[arg(long)]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct CompareCmdArgs {
    /// Baseline diagnosis.json
    #[arg(long)]
    baseline: PathBuf,
    /// Candidate diagnosis.json
    #[arg(long)]
    candidate: PathBuf,
    /// Optional sanitized baseline run metadata (including data_scale)
    #[arg(long = "baseline-meta")]
    baseline_meta: Option<PathBuf>,
    /// Optional sanitized candidate run metadata (including data_scale)
    #[arg(long = "candidate-meta")]
    candidate_meta: Option<PathBuf>,
    /// Optional regression thresholds criteria JSON
    #[arg(long)]
    criteria: Option<PathBuf>,
    /// Downgrade missing data_scale on both sides from blocking to caveat
    #[arg(long = "allow-unverified-scale")]
    allow_unverified_scale: bool,
    /// Comparison mode: `regression` (same replicas/load) or `scaling` (1 -> 2 -> N multi-replica linearity audit)
    #[arg(long, value_enum, default_value_t = CompareMode::Regression)]
    mode: CompareMode,
    /// New output directory (refuses existing paths)
    #[arg(long)]
    out: PathBuf,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Generate a synthetic L0 baseline demo report
    Demo {
        /// New output directory (refuses existing paths)
        #[arg(long)]
        out: PathBuf,
    },
    /// Analyze local sanitized Prometheus or PodMetricsList exports (L0)
    Observe {
        /// Sanitized L0 configuration JSON
        #[arg(long)]
        config: PathBuf,
        /// Local export directory
        #[arg(long)]
        data: PathBuf,
        /// New output directory (refuses existing paths)
        #[arg(long)]
        out: PathBuf,
    },
    /// Live read-only Kubernetes and Prometheus collection (L0)
    Collect(Box<CollectCmdArgs>),
    /// Offline safety review for an L1/L2/L3 load specification (zero network requests)
    Plan {
        /// Local load specification JSON
        #[arg(long)]
        spec: PathBuf,
        /// New output directory (refuses existing paths)
        #[arg(long)]
        out: PathBuf,
    },
    /// Quick guarded read-only HTTP probe (GET/HEAD only, zero hand-written spec needed)
    Quick(Box<QuickCmdArgs>),
    /// Execute a ready plan with the built-in native async engine (loopback or authorized non-prod)
    Run(Box<RunCmdArgs>),
    /// Merge a complete set of sharded run artifacts (`lc run --shard i/N`) offline into one unified run
    Merge(Box<MergeCmdArgs>),
    /// Execute stepped ceiling discovery with client + live server/node backpressure guards
    Discover(Box<DiscoverCmdArgs>),
    /// Read-only distributed trace collection from Tempo, Jaeger, or Zipkin for slow requests
    Traces(Box<TracesCmdArgs>),
    /// Read-only CPU profiling summary from offline pprof/folded/Pyroscope files or Pyroscope server
    Profile(Box<ProfileCmdArgs>),
    /// Pure-offline time-window alignment, 6-layer elimination audit, and capacity lower bound (L1-L3)
    Diagnose(Box<DiagnoseCmdArgs>),
    /// Render a self-contained zero-JS offline HTML report from diagnosis.json or discovery.json
    Report {
        /// Offline diagnosis.json (repeatable; pass 2+ to render an executive multi-scenario summary;
        /// optionally prefix with a display label: `Label=path/to/diagnosis.json`)
        #[arg(long)]
        diagnosis: Vec<String>,
        /// Offline discovery.json from `lc discover` (renders stepped capacity curve & K8s sizing card)
        #[arg(long)]
        discovery: Option<PathBuf>,
        /// Optional metrics.json from the same run (for per-second sparklines with --diagnosis)
        #[arg(long)]
        metrics: Option<PathBuf>,
        /// Optional custom report heading for executive multi-scenario summaries
        #[arg(long)]
        title: Option<String>,
        /// Optional production replica count for linear capacity reference in multi-scenario summaries
        #[arg(long)]
        prod_replicas: Option<u32>,
        /// Optional active operations per user per minute for transparent concurrent-user estimation
        #[arg(long)]
        user_rpm: Option<f64>,
        /// New output directory (refuses existing paths)
        #[arg(long)]
        out: PathBuf,
    },
    /// Verify 6-dimension comparability and compare baseline vs. candidate diagnoses (L1-L3)
    Compare(Box<CompareCmdArgs>),
    /// Run a read-only / offline stdio JSON-RPC 2.0 MCP server for coding agents
    Mcp,
}

fn parse_guard_rate(s: &str) -> Result<f64, String> {
    let v: f64 = s
        .parse()
        .map_err(|_| "rate threshold must be a number between 0 and 1".to_string())?;
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return Err("rate threshold must be between 0 and 1".into());
    }
    Ok(v)
}

fn parse_guard_seconds(s: &str) -> Result<f64, String> {
    let v: f64 = s
        .parse()
        .map_err(|_| "duration/latency value must be a positive number".to_string())?;
    if !v.is_finite() || v <= 0.0 {
        return Err("duration/latency value must be positive".into());
    }
    Ok(v)
}

fn parse_non_negative_seconds(s: &str) -> Result<f64, String> {
    let v: f64 = s
        .parse()
        .map_err(|_| "cooldown duration must be a non-negative number".to_string())?;
    if !v.is_finite() || v < 0.0 || v > 300.0 {
        return Err("cooldown duration must be between 0 and 300 seconds".into());
    }
    Ok(v)
}

fn parse_header_env_pair(raw: &str) -> Result<(String, String), String> {
    let Some((hdr, env_var)) = raw.split_once('=') else {
        return Err("expected HEADER=LC_ENV_VAR format".into());
    };
    let h = hdr.trim();
    let e = env_var.trim();
    if h.is_empty() || e.is_empty() {
        return Err("header name and LC_* env var must be non-empty".into());
    }
    Ok((h.to_string(), e.to_string()))
}

fn split_quick_url(raw: &str) -> Result<(String, String, Map<String, Value>, String), String> {
    let parsed = Url::parse(raw.trim()).map_err(|_| {
        "invalid --url; expected http://, https://, ws://, or wss:// URL without credentials"
            .to_string()
    })?;
    if !matches!(parsed.scheme(), "http" | "https" | "ws" | "wss")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(
            "--url must be an http://, https://, ws://, or wss:// URL without embedded credentials or fragments"
                .into(),
        );
    }
    let host_raw = parsed
        .host_str()
        .ok_or_else(|| "--url must include a host".to_string())?;
    let base_url = match parsed.port() {
        Some(p) => format!("{}://{host_raw}:{p}", parsed.scheme()),
        None => format!("{}://{host_raw}", parsed.scheme()),
    };
    let path = if parsed.path().is_empty() {
        "/".to_string()
    } else {
        parsed.path().to_string()
    };
    let mut query = Map::new();
    for (k, v) in parsed.query_pairs() {
        if !k.is_empty() {
            query.insert(k.into_owned(), Value::String(v.into_owned()));
        }
    }
    let sanitized_host: String = host_raw
        .trim_matches(|c| c == '[' || c == ']')
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let default_service = if sanitized_host.is_empty() {
        "quick-target".into()
    } else {
        sanitized_host
    };
    Ok((base_url, path, query, default_service))
}

fn ensure_new_out_dir(out: &Path) -> Result<(), &'static str> {
    if fs::symlink_metadata(out).is_ok() {
        return Err("output directory already exists; specify a new path");
    }
    Ok(())
}

fn create_out_dir(out: &Path) -> Result<(), &'static str> {
    ensure_new_out_dir(out)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent)
                .map_err(|_| "local file I/O failed; check path and permissions")?;
        }
    }
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(out).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            "output directory already exists; specify a new path"
        } else {
            "local file I/O failed; check path and permissions"
        }
    })
}

fn write_json_file(path: &Path, val: &Value) -> Result<(), &'static str> {
    let mut text = serde_json::to_string_pretty(val).map_err(|_| "JSON serialization failed")?;
    text.push('\n');
    fs::write(path, text).map_err(|_| "local file I/O failed; check path and permissions")
}

fn write_text_file(path: &Path, text: &str) -> Result<(), &'static str> {
    fs::write(path, text).map_err(|_| "local file I/O failed; check path and permissions")
}

fn cli_err(msg: &str) -> u8 {
    eprintln!("error: {msg}");
    2
}

pub fn run() -> u8 {
    run_from_args(env::args_os())
}

pub fn run_from_args<I, T>(iter: I) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = match Cli::try_parse_from(iter) {
        Ok(c) => c,
        Err(e) => {
            let code = e.exit_code() as u8;
            let _ = e.print();
            return code;
        }
    };
    let lang = resolve_lang(cli.lang);
    let show_progress = !cli.quiet && std::io::stderr().is_terminal();

    match cli.command {
        Commands::Demo { out } => cmd_demo(out, lang),
        Commands::Observe { config, data, out } => cmd_observe(config, data, out, lang),
        Commands::Collect(args) => cmd_collect(*args, lang),
        Commands::Plan { spec, out } => cmd_plan(spec, out, lang),
        Commands::Quick(args) => cmd_quick(*args, lang, show_progress, cli.quiet),
        Commands::Run(args) => cmd_run(*args, show_progress, cli.quiet),
        Commands::Merge(args) => cmd_merge(*args),
        Commands::Discover(args) => cmd_discover(*args, lang, show_progress),
        Commands::Traces(args) => cmd_traces(*args, lang),
        Commands::Profile(args) => cmd_profile(*args),
        Commands::Diagnose(args) => cmd_diagnose(*args, lang),
        Commands::Report {
            diagnosis,
            discovery,
            metrics,
            title,
            prod_replicas,
            user_rpm,
            out,
        } => cmd_report(
            diagnosis,
            discovery,
            metrics,
            SuiteReportOptions {
                title,
                prod_replicas,
                user_rpm,
            },
            out,
            lang,
        ),
        Commands::Compare(args) => cmd_compare(*args, lang),
        Commands::Mcp => cmd_mcp(),
    }
}

#[inline(never)]
fn cmd_mcp() -> u8 {
    match crate::mcp::serve_mcp_stdio() {
        Ok(()) => 0,
        Err(e) => cli_err(&format!("MCP stdio error: {e}")),
    }
}

#[inline(never)]
fn cmd_demo(out: PathBuf, lang: Lang) -> u8 {
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    let (mut cfg, data) = demo_data();
    if let Err(e) = validate_config(&mut cfg) {
        return cli_err(&e.to_string());
    }
    let summary = analyze_l0(&cfg, &data);
    let html = render_l0_lang(&summary, lang);
    if let Err(m) = create_out_dir(&out)
        .and_then(|_| write_json_file(&out.join("summary.json"), &summary))
        .and_then(|_| write_text_file(&out.join("report.html"), &html))
    {
        return cli_err(m);
    }
    println!(
        "{BRAND} L0 · {} · {}",
        summary["source"].as_str().unwrap_or(""),
        out.join("report.html").display()
    );
    0
}

#[inline(never)]
fn cmd_observe(config: PathBuf, data: PathBuf, out: PathBuf, lang: Lang) -> u8 {
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    let mut cfg = match read_json(&config) {
        Ok(v) => v,
        Err(e) => return cli_err(&e.to_string()),
    };
    if let Err(e) = validate_config(&mut cfg) {
        return cli_err(&e.to_string());
    }
    let raw = if cfg.get("range").is_some_and(|v| !v.is_null()) {
        history_from_dir(&cfg, &data)
    } else {
        snapshot_from_dir(&cfg, &data)
    };
    let raw = match raw {
        Ok(d) => d,
        Err(e) => return cli_err(&e.to_string()),
    };
    let summary = analyze_l0(&cfg, &raw);
    let html = render_l0_lang(&summary, lang);
    if let Err(m) = create_out_dir(&out)
        .and_then(|_| write_json_file(&out.join("summary.json"), &summary))
        .and_then(|_| write_text_file(&out.join("report.html"), &html))
    {
        return cli_err(m);
    }
    println!(
        "{BRAND} L0 · {} · {}",
        summary["source"].as_str().unwrap_or(""),
        out.join("report.html").display()
    );
    0
}

#[inline(never)]
fn cmd_collect(args: CollectCmdArgs, lang: Lang) -> u8 {
    if let Err(m) = ensure_new_out_dir(&args.out) {
        return cli_err(m);
    }
    let out = args.out;
    let cargs = CollectArgs {
        kubeconfig: args.kubeconfig,
        context: args.context,
        environment: args.environment,
        namespace: args.namespace,
        deployment: args.deployment,
        container: args.container,
        days: args.days,
        minutes: args.minutes,
        step_seconds: args.step_seconds,
        diagnostics: args.diagnostics,
        prom_namespace: args.prom_namespace,
        prom_service: args.prom_service,
        cluster: args.cluster,
        service: args.service,
        qps_counter: args.qps_counter,
        backlog_gauge: args.backlog_gauge,
        signal_profiles: args.signal_profiles,
    };
    let (cfg, raw) = match cluster::collect(&cargs) {
        Ok(pair) => pair,
        Err(e) => return cli_err(&e.to_string()),
    };
    let summary = analyze_l0(&cfg, &raw);
    let html = render_l0_lang(&summary, lang);
    if let Err(m) = create_out_dir(&out)
        .and_then(|_| write_json_file(&out.join("summary.json"), &summary))
        .and_then(|_| write_text_file(&out.join("report.html"), &html))
    {
        return cli_err(m);
    }
    println!(
        "{BRAND} L0 · {} · {}",
        summary["source"].as_str().unwrap_or(""),
        out.join("report.html").display()
    );
    0
}

#[inline(never)]
fn cmd_plan(spec: PathBuf, out: PathBuf, lang: Lang) -> u8 {
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    let spec_doc = match load_spec(&spec) {
        Ok(v) => v,
        Err(e) => {
            return cli_err(&format!(
                "invalid plan specification ({e}); check local JSON and schema constraints"
            ))
        }
    };
    let result = match review_plan(&spec_doc) {
        Ok(v) => v,
        Err(e) => {
            return cli_err(&format!(
                "invalid plan specification ({e}); check local JSON and schema constraints"
            ))
        }
    };
    let md = format!("{}\n", review_markdown_lang(&result, lang));
    if let Err(m) = create_out_dir(&out)
        .and_then(|_| write_json_file(&out.join("plan.json"), &result))
        .and_then(|_| write_text_file(&out.join("review.md"), &md))
    {
        return cli_err(m);
    }
    let stage = result["level"].as_str().unwrap_or("L1");
    let status = result["status"].as_str().unwrap_or("");
    println!(
        "{BRAND} {stage} · {status} · {}",
        out.join("review.md").display()
    );
    if status == "blocked" {
        3
    } else {
        0
    }
}

#[inline(never)]
fn cmd_quick(args: QuickCmdArgs, lang: Lang, show_progress: bool, quiet: bool) -> u8 {
    let out_opt = args.out;
    let raw_url = match args.url_pos.or(args.url_flag) {
        Some(u) => u,
        None => return cli_err("target URL is required (pass <URL> or --url <URL>)"),
    };
    let display_url = raw_url.clone();
    if let Some(ref out) = out_opt {
        if let Err(m) = ensure_new_out_dir(out) {
            return cli_err(m);
        }
    }
    let method_upper = args.method.trim().to_ascii_uppercase();
    if !matches!(method_upper.as_str(), "GET" | "HEAD") {
        return cli_err(
            "lc quick is strictly read-only and only allows GET or HEAD (use lc plan + lc run for L2 writes)",
        );
    }
    let proto_lower = args.protocol.trim().to_ascii_lowercase();
    if !matches!(
        proto_lower.as_str(),
        "http1" | "http2" | "http3" | "sse" | "websocket"
    ) {
        return cli_err("lc quick --protocol must be http1, http2, http3, sse, or websocket");
    }
    if matches!(proto_lower.as_str(), "sse" | "websocket") && method_upper == "HEAD" {
        return cli_err("lc quick --protocol sse/websocket requires GET");
    }
    if let Err(e) = crate::tls::TlsContext::from_ca_cert(args.ca_cert.as_deref()) {
        return cli_err(&e);
    }
    if args.rate <= 0 || args.duration <= 0 {
        return cli_err("--rate and --duration must be positive integers");
    }
    let (base_url, rel_path, query, default_svc) = match split_quick_url(&raw_url) {
        Ok(v) => v,
        Err(e) => return cli_err(&e),
    };
    if args.expect_json_path.is_some() != args.expect_json_type.is_some() {
        return cli_err("--expect-json-path and --expect-json-type must be provided together");
    }
    let expect_status = if proto_lower == "websocket" && args.expect_status == 200 {
        101
    } else {
        args.expect_status
    };
    let mut assertions = vec![json!({"kind": "status", "equals": expect_status})];
    if let (Some(jp), Some(jt)) = (args.expect_json_path, args.expect_json_type) {
        assertions.push(json!({"kind": "json_type", "path": jp, "equals": jt}));
    } else if let Some(needle) = args.expect_contains {
        assertions.push(json!({"kind": "body_contains", "equals": needle}));
    } else if proto_lower == "sse" {
        assertions.push(json!({"kind": "sse_events_min", "equals": 1}));
    } else {
        assertions.push(json!({
            "kind": "body_non_empty",
            "equals": method_upper != "HEAD"
        }));
    }

    let total_reqs = args.rate.saturating_mul(args.duration).max(1);
    let default_conc = if args.allow_remote_host.is_some() {
        (args.rate.saturating_mul(5)).clamp(10, 50)
    } else {
        (args.rate.saturating_mul(5)).clamp(10, 200)
    };
    let conc = args.max_concurrency.unwrap_or(default_conc);
    let mut step = json!({
        "name": "quick-probe",
        "method": method_upper,
        "protocol": proto_lower,
        "path": rel_path,
        "query": Value::Object(query),
        "effect": "read",
        "assertions": assertions,
    });
    if !args.headers_from_env.is_empty() {
        let mut hmap = BTreeMap::new();
        for (k, v) in args.headers_from_env {
            hmap.insert(k, v);
        }
        step["headers_from_env"] = json!(hmap);
    }
    let svc_name = args.service.unwrap_or(default_svc);
    let spec = json!({
        "schema": 1,
        "target": {
            "service": svc_name,
            "environment": args.environment,
            "revision": "quick",
        },
        "load": {
            "iterations_per_second": args.rate,
            "duration_seconds": args.duration,
            "max_total_requests": total_reqs,
            "max_concurrency": conc,
            "warmup": args.warmup,
            "retries": 0,
            "redirects": 0,
        },
        "scenarios": [{
            "name": "quick",
            "steps": [step],
        }],
    });
    let reviewed = match review_plan(&spec) {
        Ok(r) if r["status"].as_str() == Some("ready") => r,
        Ok(r) => {
            return cli_err(&format!(
                "quick probe blocked by safety review: {}",
                r["findings"]
            ));
        }
        Err(e) => return cli_err(&format!("invalid quick probe parameters ({e})")),
    };

    let (execution, cleanup_out) = if let Some(ref out) = out_opt {
        if let Err(m) = create_out_dir(out) {
            return cli_err(m);
        }
        let plan_path = out.join("plan.json");
        if let Err(m) = write_json_file(&plan_path, &reviewed) {
            return cli_err(m);
        }
        match load_execution_plan(
            &plan_path,
            "quick",
            &base_url,
            args.allow_remote_host.as_deref(),
        ) {
            Ok(v) => (v, true),
            Err(e) => {
                let _ = fs::remove_dir_all(out);
                return cli_err(&e.to_string());
            }
        }
    } else {
        let scratch =
            env::temp_dir().join(format!("lc-quick-plan-{}.json", Uuid::new_v4().simple()));
        if let Err(m) = write_json_file(&scratch, &reviewed) {
            return cli_err(m);
        }
        let res = load_execution_plan(
            &scratch,
            "quick",
            &base_url,
            args.allow_remote_host.as_deref(),
        );
        let _ = fs::remove_file(&scratch);
        match res {
            Ok(v) => (v, false),
            Err(e) => return cli_err(&e.to_string()),
        }
    };
    if !args.dry_run {
        let missing: Vec<String> = required_env_headers(&execution)
            .into_iter()
            .filter(|name| env::var(name).map(|v| v.is_empty()).unwrap_or(true))
            .collect();
        if !missing.is_empty() {
            if cleanup_out {
                if let Some(ref out) = out_opt {
                    let _ = fs::remove_dir_all(out);
                }
            }
            return cli_err(&format!(
                "missing runtime auth header environment variable(s) (values are never written to disk): {}",
                missing.join(", ")
            ));
        }
    }

    let run_id = Uuid::new_v4().simple().to_string();
    let policy = RunPolicy {
        max_error_rate: Some(args.max_error_rate),
        max_stale_seconds: Some(args.max_stale_seconds),
        max_p95_latency_ms: args.max_p95_latency_ms,
        max_terminal_failure_rate: None,
        stop_file: args.stop_file,
        poll_interval: 0.5,
        min_latency_samples: 20,
        keep_alive: !args.no_keepalive,
        trace_w3c: !args.no_trace_w3c,
        runtime_params: BTreeMap::new(),
        server_guard: None,
        show_progress,
        shard: None,
        run_group: None,
        ca_cert: args.ca_cert,
        warmup: args.warmup,
    };
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(_) => return cli_err("failed to initialize async runtime"),
    };
    let outcome = rt.block_on(run_execution(&execution, &run_id, &policy, args.dry_run));
    if let Some(ref out) = out_opt {
        if let Some(metrics_doc) = &outcome.metrics_doc {
            if let Err(m) = write_json_file(&out.join("metrics.json"), metrics_doc) {
                return cli_err(m);
            }
        }
        if let Err(m) = write_json_file(&out.join("execution.json"), &outcome.descriptor) {
            return cli_err(m);
        }
    }
    let status = outcome.descriptor["status"].as_str().unwrap_or("");
    if quiet {
        if let Some(ref out) = out_opt {
            println!(
                "{BRAND} L1 · {status} · {}",
                out.join("execution.json").display()
            );
        } else {
            println!("{BRAND} L1 · {status} · terminal");
        }
    } else {
        let use_color = std::io::stdout().is_terminal() && env::var_os("NO_COLOR").is_none();
        let card = format_quick_terminal_report(
            &outcome.descriptor,
            &method_upper,
            &display_url,
            &proto_lower,
            args.duration as f64,
            out_opt.as_deref(),
            lang,
            use_color,
        );
        print!("{card}");
    }
    outcome.exit_code
}

#[allow(clippy::too_many_arguments)]
fn format_quick_terminal_report(
    descriptor: &Value,
    method: &str,
    url: &str,
    protocol: &str,
    planned_dur_s: f64,
    out_dir: Option<&Path>,
    lang: Lang,
    use_color: bool,
) -> String {
    use crate::i18n;
    use std::fmt::Write as _;

    let status = descriptor["status"].as_str().unwrap_or("unknown");
    let (status_lbl, status_ansi) = match status {
        "passed" => (i18n::quick_term("passed", lang), "\x1b[1;32m"),
        "stopped" => (i18n::quick_term("stopped", lang), "\x1b[1;33m"),
        "dry-run" => (i18n::quick_term("dry_run", lang), "\x1b[1;36m"),
        _ => (i18n::quick_term("failed", lang), "\x1b[1;31m"),
    };
    let proto_badge = match protocol {
        "http1" => "HTTP/1.1",
        "http2" => "HTTP/2",
        "http3" => "HTTP/3",
        "sse" => "SSE",
        "websocket" => "WebSocket",
        other => other,
    };
    let (bold, dim, reset, st_col) = if use_color {
        ("\x1b[1m", "\x1b[2m", "\x1b[0m", status_ansi)
    } else {
        ("", "", "", "")
    };
    let rule = "─".repeat(64);
    let label_pad = |key: &str| -> String {
        let lbl = i18n::quick_term(key, lang);
        // CJK chars occupy ~2 terminal cells; compute approximate display width for crisp alignment.
        let width: usize = lbl.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
        let pad = 12usize.saturating_sub(width);
        format!("{lbl}{}", " ".repeat(pad))
    };

    let mut out = String::new();
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "{bold}{}{reset} · {st_col}{status_lbl}{reset}  {dim}[{proto_badge}]{reset}",
        i18n::quick_term("title", lang)
    );
    let _ = writeln!(out, "{dim}{rule}{reset}");
    let _ = writeln!(out, "  {dim}{}{reset}{method} {url}", label_pad("target"));

    if status != "dry-run" {
        let sum = &descriptor["summary"];
        let dur_s = descriptor["window"]["actual_duration_seconds"]
            .as_f64()
            .unwrap_or(planned_dur_s)
            .max(0.001);
        let reqs = sum["actual_requests"].as_u64().unwrap_or(0);
        let failed = sum["http_failed_requests"].as_u64().unwrap_or(0);
        let biz_ok = sum["business_ok_requests"].as_u64().unwrap_or(0);
        let peak_vus = sum["peak_vus"].as_u64();
        let rps = reqs as f64 / dur_s;
        let err_pct = if reqs > 0 {
            (failed as f64 / reqs as f64) * 100.0
        } else {
            0.0
        };
        let ok_pct = if reqs > 0 {
            (biz_ok as f64 / reqs as f64) * 100.0
        } else {
            0.0
        };
        let _ = writeln!(
            out,
            "  {dim}{}{reset}{}",
            label_pad("throughput"),
            i18n::quick_term_throughput(reqs, dur_s, rps, peak_vus, lang)
        );
        let _ = writeln!(
            out,
            "  {dim}{}{reset}{}",
            label_pad("result"),
            i18n::quick_term_result(ok_pct, biz_ok, reqs, err_pct, failed, lang)
        );
        if reqs > 0 {
            let lat = &sum["latency_ms"];
            let p50 = lat["p50"].as_f64().unwrap_or(0.0);
            let p95 = lat["p95"].as_f64().unwrap_or(0.0);
            let p99 = lat["p99"].as_f64().unwrap_or(0.0);
            let max = lat["max"].as_f64().unwrap_or(0.0);
            let _ = writeln!(
                out,
                "  {dim}{}{reset}{}",
                label_pad("latency"),
                i18n::quick_term_latency(p50, p95, p99, max, lang)
            );
            let tb = &sum["timing_breakdown_ms"];
            if tb.is_object() {
                let conn = tb["connecting"]["p95"].as_f64().unwrap_or(0.0);
                let tls = tb["tls_handshaking"]["p95"].as_f64().unwrap_or(0.0);
                let wait = tb["waiting"]["p95"].as_f64().unwrap_or(0.0);
                let recv = tb["receiving"]["p95"].as_f64().unwrap_or(0.0);
                let _ = writeln!(
                    out,
                    "  {dim}{}{reset}{}",
                    label_pad("phases"),
                    i18n::quick_term_phases(conn, tls, wait, recv, lang)
                );
            }
        }
        if let Some(wu) = descriptor.get("warmup").filter(|v| v.is_object()) {
            let conv = wu["converged"].as_bool().unwrap_or(false);
            let act = wu["actual_seconds"].as_f64().unwrap_or(0.0);
            let wreqs = wu["warmup_requests"].as_u64().unwrap_or(0);
            let _ = writeln!(
                out,
                "  {dim}{}{reset}{}",
                label_pad("warmup"),
                i18n::quick_term_warmup(conv, act, wreqs, lang)
            );
        }
        if let Some(sse) = sum.get("sse_metrics").filter(|v| v.is_object()) {
            let evs = sse["events_total"].as_u64().unwrap_or(0);
            let avg = sse["avg_events_per_stream"].as_f64().unwrap_or(0.0);
            let ttft50 = sse["ttft_ms"]["p50"].as_f64().unwrap_or(0.0);
            let ttft95 = sse["ttft_ms"]["p95"].as_f64().unwrap_or(0.0);
            let _ = writeln!(
                out,
                "  {dim}{}{reset}{}",
                label_pad("sse"),
                i18n::quick_term_sse(evs, avg, ttft50, ttft95, lang)
            );
        }
        if let Some(ws) = sum.get("websocket_metrics").filter(|v| v.is_object()) {
            let recv = ws["messages_received"].as_u64().unwrap_or(0);
            let comp_pct = ws["connection_completion_rate"].as_f64().unwrap_or(0.0) * 100.0;
            let rtt50 = ws["rtt_ms"]["p50"].as_f64().unwrap_or(0.0);
            let rtt95 = ws["rtt_ms"]["p95"].as_f64().unwrap_or(0.0);
            let _ = writeln!(
                out,
                "  {dim}{}{reset}{}",
                label_pad("ws"),
                i18n::quick_term_ws(recv, comp_pct, rtt50, rtt95, lang)
            );
        }
        if status != "passed" {
            if let Some(reason) = descriptor
                .get("reason")
                .and_then(|v| v.as_str())
                .filter(|r| !r.is_empty() && *r != "process_exit")
            {
                let _ = writeln!(out, "  {dim}{}{reset}{reason}", label_pad("stop_reason"));
            }
        }
        if let Some(arr) = sum.get("error_breakdown").and_then(|v| v.as_array()) {
            for (idx, item) in arr.iter().take(3).enumerate() {
                let code = item["code"].as_str().unwrap_or("error");
                let count = item["count"].as_u64().unwrap_or(0);
                let sample = item["sample"].as_str().unwrap_or("");
                let prefix = if idx == 0 {
                    label_pad("errors")
                } else {
                    " ".repeat(12)
                };
                if sample.is_empty() {
                    let _ = writeln!(out, "  {dim}{prefix}{reset}{code} x{count}");
                } else {
                    let _ = writeln!(out, "  {dim}{prefix}{reset}{code} x{count}: {sample}");
                }
            }
        }
    }
    if let Some(dir) = out_dir {
        let _ = writeln!(
            out,
            "  {dim}{}{reset}{}",
            label_pad("artifacts"),
            dir.join("execution.json").display()
        );
    }
    let _ = writeln!(out, "{dim}{rule}{reset}");
    out
}

fn print_error_breakdown_summary(summary: &Value) {
    let Some(arr) = summary.get("error_breakdown").and_then(|v| v.as_array()) else {
        return;
    };
    for item in arr.iter().take(3) {
        let code = item["code"].as_str().unwrap_or("error");
        let count = item["count"].as_u64().unwrap_or(0);
        let sample = item["sample"].as_str().unwrap_or("");
        if sample.is_empty() {
            eprintln!("[lc errors] {code} x{count}");
        } else {
            eprintln!("[lc errors] {code} x{count}: {sample}");
        }
    }
}

#[inline(never)]
fn cmd_run(args: RunCmdArgs, show_progress: bool, quiet: bool) -> u8 {
    let out = args.out;
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    let runtime_params = match collect_runtime_params(&args.params) {
        Ok(m) => m,
        Err(e) => return cli_err(&e),
    };
    if args.run_group.is_some() && args.shard.is_none() {
        return cli_err("--run-group requires --shard INDEX/TOTAL");
    }
    if args.warmup && args.shard.is_some() {
        return cli_err("--warmup cannot be combined with --shard (shards must share synchronized measurement windows)");
    }
    if let Err(e) = crate::tls::TlsContext::from_ca_cert(args.ca_cert.as_deref()) {
        return cli_err(&e);
    }
    let mut execution = match load_execution_plan_for_shard(
        &args.plan,
        &args.scenario,
        &args.base_url,
        args.allow_remote_host.as_deref(),
        args.shard,
    ) {
        Ok(v) => v,
        Err(e) => return cli_err(&e.to_string()),
    };
    if let Some(shard) = args.shard {
        if execution["load"]["warmup"].as_bool().unwrap_or(false) {
            return cli_err("plan.load.warmup cannot be combined with --shard");
        }
        execution = match apply_shard_to_execution(&execution, shard, args.run_group.as_deref()) {
            Ok(v) => v,
            Err(e) => return cli_err(&e.to_string()),
        };
    }
    if execution["target_scope"].as_str() == Some("remote_authorized")
        && !args.dry_run
        && (args.max_error_rate.is_none() || args.max_stale_seconds.is_none())
    {
        return cli_err(
            "remote authorized runs require both --max-error-rate and --max-stale-seconds",
        );
    }
    if !args.dry_run {
        let missing: Vec<String> = required_env_headers(&execution)
            .into_iter()
            .filter(|name| env::var(name).map(|v| v.is_empty()).unwrap_or(true))
            .collect();
        if !missing.is_empty() {
            return cli_err(&format!(
                "missing runtime auth header environment variable(s) (values are never written to disk): {}",
                missing.join(", ")
            ));
        }
    }
    if let Err(m) = create_out_dir(&out) {
        return cli_err(m);
    }

    let run_id = match (args.shard, args.run_group.as_deref()) {
        (Some(s), Some(g)) => format!("{g}-s{}of{}", s.index, s.total),
        (Some(s), None) => format!("{}-s{}of{}", Uuid::new_v4().simple(), s.index, s.total),
        (None, _) => Uuid::new_v4().simple().to_string(),
    };
    let policy = RunPolicy {
        max_error_rate: args.max_error_rate,
        max_stale_seconds: args.max_stale_seconds,
        max_p95_latency_ms: args.max_p95_latency_ms,
        max_terminal_failure_rate: args.max_terminal_failure_rate,
        stop_file: args.stop_file,
        poll_interval: args.poll_interval,
        min_latency_samples: 20,
        keep_alive: !args.no_keepalive,
        trace_w3c: !args.no_trace_w3c,
        runtime_params,
        server_guard: None,
        show_progress,
        shard: args.shard,
        run_group: args.run_group,
        ca_cert: args.ca_cert,
        warmup: args.warmup,
    };

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(_) => return cli_err("failed to initialize async runtime"),
    };
    let outcome = rt.block_on(run_execution(&execution, &run_id, &policy, args.dry_run));

    if let Some(metrics_doc) = &outcome.metrics_doc {
        if let Err(m) = write_json_file(&out.join("metrics.json"), metrics_doc) {
            return cli_err(m);
        }
    }
    if let Err(m) = write_json_file(&out.join("execution.json"), &outcome.descriptor) {
        return cli_err(m);
    }
    if !args.dry_run && !quiet {
        print_error_breakdown_summary(&outcome.descriptor["summary"]);
    }
    let status = outcome.descriptor["status"].as_str().unwrap_or("");
    let stage = outcome.descriptor["level"].as_str().unwrap_or("L1");
    println!(
        "{BRAND} {stage} · {status} · {}",
        out.join("execution.json").display()
    );
    outcome.exit_code
}

#[inline(never)]
fn cmd_merge(args: MergeCmdArgs) -> u8 {
    let out = args.out;
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    let outcome = match merge_shards(&args.inputs, args.allow_non_overlapping) {
        Ok(v) => v,
        Err(e) => return cli_err(&e.to_string()),
    };
    if let Err(m) = create_out_dir(&out)
        .and_then(|_| write_json_file(&out.join("metrics.json"), &outcome.metrics))
        .and_then(|_| write_json_file(&out.join("execution.json"), &outcome.execution))
    {
        return cli_err(m);
    }
    let status = outcome.execution["status"].as_str().unwrap_or("");
    let stage = outcome.execution["level"].as_str().unwrap_or("L1");
    let total = outcome.execution["sharding"]["total_shards"]
        .as_u64()
        .unwrap_or(0);
    println!(
        "{BRAND} {stage} · MERGE ({total} shards) · {status} · {}",
        out.join("execution.json").display()
    );
    outcome.exit_code
}

#[inline(never)]
fn cmd_discover(args: DiscoverCmdArgs, lang: Lang, show_progress: bool) -> u8 {
    let out = args.out;
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    let rates = match parse_rates_csv(&args.rates) {
        Ok(r) => r,
        Err(e) => return cli_err(&e),
    };
    let runtime_params = match collect_runtime_params(&args.params) {
        Ok(m) => m,
        Err(e) => return cli_err(&e),
    };
    let wants_server_guard =
        args.max_host_cpu_ratio.is_some() || args.max_pod_memory_ratio.is_some();
    if wants_server_guard && args.telemetry_url.is_none() && args.kubeconfig.is_none() {
        return cli_err(
            "--max-host-cpu-ratio and --max-pod-memory-ratio require --telemetry-url or --kubeconfig with --namespace",
        );
    }
    if args.telemetry_url.is_some() && args.kubeconfig.is_some() {
        return cli_err("specify either --telemetry-url or --kubeconfig, not both");
    }
    if let Err(e) = crate::tls::TlsContext::from_ca_cert(args.ca_cert.as_deref()) {
        return cli_err(&e);
    }
    let execution = match load_execution_plan_with_guard_mode(
        &args.plan,
        &args.scenario,
        &args.base_url,
        args.allow_remote_host.as_deref(),
        wants_server_guard,
    ) {
        Ok(v) => v,
        Err(e) => return cli_err(&e.to_string()),
    };
    if execution["target_scope"].as_str() == Some("remote_authorized")
        && !args.dry_run
        && (args.max_error_rate.is_none() || args.max_stale_seconds.is_none())
    {
        return cli_err(
            "remote authorized discovery requires both --max-error-rate and --max-stale-seconds",
        );
    }
    if !args.dry_run {
        let missing: Vec<String> = required_env_headers(&execution)
            .into_iter()
            .filter(|name| env::var(name).map(|v| v.is_empty()).unwrap_or(true))
            .collect();
        if !missing.is_empty() {
            return cli_err(&format!(
                "missing runtime auth header environment variable(s) (values are never written to disk): {}",
                missing.join(", ")
            ));
        }
    }

    let server_guard = if let Some(t_url) = args.telemetry_url {
        Some(ServerBackpressureGuard {
            max_host_cpu_ratio: args.max_host_cpu_ratio,
            max_pod_memory_ratio: args.max_pod_memory_ratio,
            poll_interval_seconds: args.poll_interval,
            source: ServerTelemetrySource::DirectPrometheus {
                base_url: t_url,
                namespace: args.namespace,
                container: args.container,
                cluster: args.cluster,
                cpu_limit_cores: None,
                memory_limit_mib: None,
                replicas: Some(1),
            },
        })
    } else if let Some(kc) = args.kubeconfig {
        let Some(ns) = args.namespace else {
            return cli_err("--kubeconfig live telemetry requires --namespace");
        };
        let env_alias = execution["target"]["environment"]
            .as_str()
            .unwrap_or("lab")
            .to_string();
        let cargs = CollectArgs {
            kubeconfig: kc,
            context: args.context,
            environment: env_alias,
            namespace: ns,
            deployment: args.deployment,
            container: args.container,
            days: None,
            minutes: Some(2),
            step_seconds: Some(10),
            diagnostics: false,
            prom_namespace: args.prom_namespace,
            prom_service: args.prom_service,
            cluster: args.cluster,
            service: None,
            qps_counter: None,
            backlog_gauge: None,
            signal_profiles: Vec::new(),
        };
        let (proxy_base, meta_ctr, cpu_lim, mem_lim, reps) = if args.dry_run {
            (
                "/dry-run".to_string(),
                cargs.container.clone().unwrap_or_else(|| "app".to_string()),
                None,
                None,
                Some(1),
            )
        } else {
            let meta = match cluster::resolve_workload_metadata(&cargs) {
                Ok(m) => m,
                Err(e) => return cli_err(&e.to_string()),
            };
            let pbase =
                match crate::prometheus::discover_proxy_base(&cargs, &cluster::kubectl_get_raw) {
                    Ok(p) => p,
                    Err(e) => return cli_err(&e.to_string()),
                };
            (
                pbase,
                meta.container,
                meta.cpu_limit_cores,
                meta.memory_limit_mib,
                Some(meta.replicas),
            )
        };
        Some(ServerBackpressureGuard {
            max_host_cpu_ratio: args.max_host_cpu_ratio,
            max_pod_memory_ratio: args.max_pod_memory_ratio,
            poll_interval_seconds: args.poll_interval.max(1.0),
            source: ServerTelemetrySource::KubePrometheus {
                args: Box::new(cargs),
                proxy_base,
                container: meta_ctr,
                cpu_limit_cores: cpu_lim,
                memory_limit_mib: mem_lim,
                replicas: reps,
            },
        })
    } else {
        None
    };

    let policy = RunPolicy {
        max_error_rate: args.max_error_rate,
        max_stale_seconds: args.max_stale_seconds,
        max_p95_latency_ms: args.max_p95_latency_ms,
        max_terminal_failure_rate: args.max_terminal_failure_rate,
        stop_file: args.stop_file,
        poll_interval: args.poll_interval,
        min_latency_samples: 20,
        keep_alive: !args.no_keepalive,
        trace_w3c: !args.no_trace_w3c,
        runtime_params,
        server_guard,
        show_progress,
        shard: None,
        run_group: None,
        ca_cert: args.ca_cert,
        warmup: false,
    };
    let cfg = DiscoverConfig {
        execution,
        rates,
        step_duration: args.step_duration,
        max_concurrency: args.max_concurrency,
        cooldown_seconds: args.cooldown_seconds,
        policy,
        dry_run: args.dry_run,
        out_dir: out.clone(),
    };
    if let Err(m) = validate_discover_limits(&cfg) {
        return cli_err(&m);
    }
    if let Err(m) = create_out_dir(&out) {
        return cli_err(m);
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(_) => return cli_err("failed to initialize async runtime"),
    };
    let doc = match rt.block_on(run_discovery(&cfg)) {
        Ok(d) => d,
        Err(e) => return cli_err(&e),
    };
    let md = format!("{}\n", discovery_markdown_lang(&doc, lang));
    let html = render_discovery_lang(&doc, lang);
    if let Err(m) = write_json_file(&out.join("discovery.json"), &doc)
        .and_then(|_| write_text_file(&out.join("discovery.md"), &md))
        .and_then(|_| write_text_file(&out.join("report.html"), &html))
    {
        return cli_err(m);
    }
    let status = doc["status"].as_str().unwrap_or("");
    println!(
        "{BRAND} DISCOVER · {status} · {}",
        out.join("report.html").display()
    );
    0
}

#[inline(never)]
fn cmd_traces(args: TracesCmdArgs, lang: Lang) -> u8 {
    let out = args.out;
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    let targs = TraceCollectArgs {
        execution: args.execution,
        kubeconfig: args.kubeconfig,
        context: args.context,
        trace_namespace: args.trace_namespace,
        trace_service: args.trace_service,
        trace_port: args.trace_port,
        backend_url: args.backend_url,
        backend: args.backend,
        limit: args.limit,
    };
    let doc = match collect_traces(&targs) {
        Ok(v) => v,
        Err(e) => return cli_err(&e.to_string()),
    };
    let md = format!("{}\n", traces_markdown_lang(&doc, lang));
    if let Err(m) = create_out_dir(&out)
        .and_then(|_| write_json_file(&out.join("traces.json"), &doc))
        .and_then(|_| write_text_file(&out.join("traces.md"), &md))
    {
        return cli_err(m);
    }
    let bname = doc["backend"].as_str().unwrap_or("auto");
    let found = doc["found_traces"].as_u64().unwrap_or(0);
    let queried = doc["queried_traces"].as_u64().unwrap_or(0);
    println!(
        "{BRAND} TRACES · {bname} ({found}/{queried}) · {}",
        out.join("traces.md").display()
    );
    0
}

#[inline(never)]
fn cmd_profile(args: ProfileCmdArgs) -> u8 {
    let out = args.out;
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    let pargs = crate::profiling::ProfileCollectArgs {
        input: args.input,
        execution: args.execution,
        backend_url: args.backend_url,
        kubeconfig: args.kubeconfig,
        context: args.context,
        profile_namespace: args.profile_namespace,
        profile_service: args.profile_service,
        profile_port: args.profile_port,
        query: args.query,
        from_unix: args.from_unix,
        until_unix: args.until_unix,
        top_n: args.top.clamp(1, 50),
    };
    let doc = match crate::profiling::collect_profile(&pargs) {
        Ok(v) => v,
        Err(e) => return cli_err(&e.to_string()),
    };
    let md = crate::profiling::render_profile_markdown(&doc);
    if let Err(m) = create_out_dir(&out)
        .and_then(|_| write_json_file(&out.join("profile.json"), &doc))
        .and_then(|_| write_text_file(&out.join("profile.md"), &md))
    {
        return cli_err(m);
    }
    let src = doc["source"].as_str().unwrap_or("profile");
    let cnt = doc["top_functions"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(0);
    println!(
        "{BRAND} PROFILE · {src} ({cnt} funcs) · {}",
        out.join("profile.md").display()
    );
    0
}

#[inline(never)]
fn cmd_diagnose(args: DiagnoseCmdArgs, lang: Lang) -> u8 {
    let out = args.out;
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    let runtime_params = match collect_runtime_params(&args.params) {
        Ok(m) => m,
        Err(e) => return cli_err(&e),
    };
    let opts = DiagnoseOptions {
        service_path: args.service.as_deref(),
        dependencies_path: args.dependencies.as_deref(),
        dep_services: &args.dep_services,
        criteria_path: args.criteria.as_deref(),
        traces_path: args.traces.as_deref(),
        profile_path: args.profile.as_deref(),
        runtime_params: &runtime_params,
        lang,
    };
    let result = match diagnose_run_with_options(&args.execution, &opts) {
        Ok(v) => v,
        Err(e) => return cli_err(&e.to_string()),
    };
    let md = format!("{}\n", diagnosis_markdown_lang(&result, lang));
    if let Err(m) = create_out_dir(&out)
        .and_then(|_| write_json_file(&out.join("diagnosis.json"), &result))
        .and_then(|_| write_text_file(&out.join("diagnosis.md"), &md))
    {
        return cli_err(m);
    }
    let verdict = result["verdict"].as_str().unwrap_or("");
    let stage = result["level"].as_str().unwrap_or("L1");
    println!(
        "{BRAND} {stage} · {verdict} · {}",
        out.join("diagnosis.md").display()
    );
    if verdict == "verified_lower_bound" {
        0
    } else {
        3
    }
}

#[inline(never)]
fn cmd_report(
    diagnoses: Vec<String>,
    discovery: Option<PathBuf>,
    metrics: Option<PathBuf>,
    suite_opts: SuiteReportOptions,
    out: PathBuf,
    lang: Lang,
) -> u8 {
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    if let Some(rep) = suite_opts.prod_replicas {
        if rep == 0 {
            return cli_err("--prod-replicas must be greater than zero");
        }
    }
    if let Some(rpm) = suite_opts.user_rpm {
        if !rpm.is_finite() || rpm <= 0.0 {
            return cli_err("--user-rpm must be a positive finite number");
        }
    }
    match (diagnoses.as_slice(), discovery) {
        ([_, ..], Some(_)) => cli_err("specify either --diagnosis or --discovery, not both"),
        ([], None) => {
            cli_err("specify --diagnosis <diagnosis.json> or --discovery <discovery.json>")
        }
        ([], Some(disc_path)) => {
            if metrics.is_some() {
                return cli_err("--metrics is only supported with --diagnosis");
            }
            let disc = match read_json(&disc_path) {
                Ok(v)
                    if v["schema"].as_i64() == Some(1)
                        && v["kind"].as_str() == Some("discovery")
                        && v["tiers"].is_array() =>
                {
                    v
                }
                _ => return cli_err("invalid discovery.json input"),
            };
            let html = render_discovery_lang(&disc, lang);
            if let Err(m) = create_out_dir(&out)
                .and_then(|_| write_json_file(&out.join("discovery.json"), &disc))
                .and_then(|_| write_text_file(&out.join("report.html"), &html))
            {
                return cli_err(m);
            }
            let status = disc["status"].as_str().unwrap_or("");
            println!(
                "{BRAND} DISCOVER · {status} · {}",
                out.join("report.html").display()
            );
            0
        }
        ([single], None)
            if suite_opts.title.is_none()
                && suite_opts.prod_replicas.is_none()
                && suite_opts.user_rpm.is_none() =>
        {
            let (_, diag_path) = parse_labeled_diag_spec(single);
            let diag = match load_diagnosis(&diag_path) {
                Ok(v) => v,
                Err(_) => return cli_err("invalid report inputs or mismatched run ID"),
            };
            let metrics_doc = match metrics {
                Some(p) => match load_metrics_optional(&p) {
                    Ok(v) => Some(v),
                    Err(_) => return cli_err("invalid report inputs or mismatched run ID"),
                },
                None => None,
            };
            if let Some(m) = &metrics_doc {
                if !diag["run"].is_null() && !m["run"].is_null() && m["run"] != diag["run"] {
                    return cli_err("invalid report inputs or mismatched run ID");
                }
            }
            let html = render_diagnosis_lang(&diag, metrics_doc.as_ref(), lang);
            if let Err(m) = create_out_dir(&out)
                .and_then(|_| write_json_file(&out.join("diagnosis.json"), &diag))
                .and_then(|_| write_text_file(&out.join("report.html"), &html))
            {
                return cli_err(m);
            }
            let verdict = diag["verdict"].as_str().unwrap_or("");
            let stage = diag
                .pointer("/facts/planned/level")
                .and_then(|v| v.as_str())
                .or_else(|| diag["level"].as_str())
                .map(|s| {
                    if matches!(s, "L1" | "L2" | "L3") {
                        s
                    } else {
                        "L1"
                    }
                })
                .unwrap_or("L1");
            println!(
                "{BRAND} {stage} · {verdict} · {}",
                out.join("report.html").display()
            );
            0
        }
        (many, None) => {
            if metrics.is_some() {
                return cli_err("--metrics is only supported with a single --diagnosis report");
            }
            let mut loaded: Vec<(Option<String>, Value)> = Vec::with_capacity(many.len());
            for raw in many {
                let (label, path) = parse_labeled_diag_spec(raw);
                let diag = match load_diagnosis(&path) {
                    Ok(v) => v,
                    Err(e) => return cli_err(&format!("invalid diagnosis.json input: {e}")),
                };
                loaded.push((label, diag));
            }
            let inputs: Vec<SuiteScenarioInput<'_>> = loaded
                .iter()
                .map(|(label, diag)| SuiteScenarioInput {
                    label: label.clone(),
                    diagnosis: diag,
                })
                .collect();
            let summary = build_suite_summary(&inputs, &suite_opts);
            let html = render_suite_lang(&inputs, &suite_opts, lang);
            if let Err(m) = create_out_dir(&out)
                .and_then(|_| write_json_file(&out.join("suite.json"), &summary))
                .and_then(|_| write_text_file(&out.join("report.html"), &html))
            {
                return cli_err(m);
            }
            let status = summary["status"].as_str().unwrap_or("review");
            println!(
                "{BRAND} SUITE · {status} · {}",
                out.join("report.html").display()
            );
            0
        }
    }
}

pub(crate) fn parse_labeled_diag_spec(raw: &str) -> (Option<String>, PathBuf) {
    let direct = PathBuf::from(raw);
    if direct.exists() {
        return (None, direct);
    }
    if let Some((label, path)) = raw.split_once('=') {
        let l = label.trim();
        let p = path.trim();
        if !l.is_empty() && !p.is_empty() {
            return (Some(l.to_string()), PathBuf::from(p));
        }
    }
    (None, direct)
}

#[inline(never)]
fn cmd_compare(args: CompareCmdArgs, lang: Lang) -> u8 {
    let out = args.out;
    if let Err(m) = ensure_new_out_dir(&out) {
        return cli_err(m);
    }
    let comparison = match compare_diagnoses_with_mode(
        &args.baseline,
        &args.candidate,
        args.baseline_meta.as_deref(),
        args.candidate_meta.as_deref(),
        args.criteria.as_deref(),
        args.allow_unverified_scale,
        args.mode,
        lang,
    ) {
        Ok(v) => v,
        Err(_) => return cli_err("invalid comparison inputs; check sanitized local JSON files"),
    };
    let md = format!("{}\n", comparison_markdown_lang(&comparison, lang));
    let html = render_comparison_lang(&comparison, lang);
    if let Err(m) = create_out_dir(&out)
        .and_then(|_| write_json_file(&out.join("comparison.json"), &comparison))
        .and_then(|_| write_text_file(&out.join("comparison.md"), &md))
        .and_then(|_| write_text_file(&out.join("report.html"), &html))
    {
        return cli_err(m);
    }
    let verdict = comparison["verdict"].as_str().unwrap_or("");
    let stage = comparison["level"].as_str().unwrap_or("L1");
    println!(
        "{BRAND} {stage} · {verdict} · {}",
        out.join("report.html").display()
    );
    if matches!(verdict, "no_regression" | "scaling_linear") {
        0
    } else {
        3
    }
}
