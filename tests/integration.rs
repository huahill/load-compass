use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use loadcompass::cli::run_from_args;
use loadcompass::cluster::{collect_with, CollectArgs};
use loadcompass::diagnosis::diagnose_run;
use loadcompass::observations::{analyze_l0, quantity};
use loadcompass::planning::{review_plan, validate_spec_doc};
use loadcompass::regression::compare_diagnoses;
use loadcompass::report::{render_comparison, render_diagnosis, render_l0};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use uuid::Uuid;

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("lc-test-{prefix}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_json_file(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn write_json_file(path: &Path, val: &Value) {
    fs::write(path, serde_json::to_string_pretty(val).unwrap()).unwrap();
}

fn assert_safe_html(html: &str) {
    assert!(html.contains("default-src 'none'; style-src 'unsafe-inline'"));
    assert!(!html.to_lowercase().contains("<script"));
    assert!(!html.contains("http://") && !html.contains("https://"));
}

#[test]
fn l0_demo_and_quantity_and_existing_out_refused() {
    assert!((quantity("500m", false).unwrap() - 0.5).abs() < 1e-9);
    assert!((quantity("250000000n", false).unwrap() - 0.25).abs() < 1e-9);
    assert!((quantity("256Mi", true).unwrap() - 256.0).abs() < 1e-9);
    assert!((quantity("1Gi", true).unwrap() - 1024.0).abs() < 1e-9);
    assert!(quantity("-5m", false).is_err());

    let tmp = TempDir::new("demo");
    let out = tmp.path().join("demo-out");
    let code = run_from_args(["lc", "demo", "--out", out.to_str().unwrap()]);
    assert_eq!(code, 0);
    let summary = read_json_file(&out.join("summary.json"));
    assert_eq!(summary["schema"], 1);
    assert_eq!(summary["level"], "L0");
    assert_eq!(summary["source"], "synthetic");
    let html = fs::read_to_string(out.join("report.html")).unwrap();
    assert_safe_html(&html);
    assert!(html.contains("LoadCompass"));

    // Existing --out directory must be refused (exit 2)
    let code2 = run_from_args(["lc", "demo", "--out", out.to_str().unwrap()]);
    assert_eq!(code2, 2);
}

#[test]
fn l0_collect_with_mock_k8s_and_prometheus_multi_standard_adapters() {
    let tmp = TempDir::new("collect");
    let kube = tmp.path().join("kube.yml");
    fs::write(&kube, "apiVersion: v1\nkind: Config\n").unwrap();

    let args = CollectArgs {
        kubeconfig: kube,
        context: None,
        environment: "staging".into(),
        namespace: "payments".into(),
        deployment: Some("checkout-api".into()),
        container: Some("api".into()),
        days: None,
        minutes: Some(15),
        step_seconds: Some(30),
        diagnostics: true,
        prom_namespace: Some("monitoring".into()),
        prom_service: Some("prometheus".into()),
        cluster: None,
        service: None,
        qps_counter: None,
        backlog_gauge: None,
        signal_profiles: Vec::new(),
    };

    let mock_get = |_a: &CollectArgs,
                    path: &str,
                    _label: &str|
     -> loadcompass::observations::Result<Value> {
        if path.contains("/apis/apps/v1/namespaces/payments/deployments/checkout-api") {
            return Ok(json!({
                "kind": "Deployment",
                "metadata": {
                    "name": "checkout-api",
                    "namespace": "payments",
                    "uid": "dep-1",
                    "annotations": {"deployment.kubernetes.io/revision": "7"}
                },
                "spec": {
                    "replicas": 2,
                    "selector": {"matchLabels": {"app": "checkout-api"}},
                    "template": {
                        "spec": {
                            "containers": [{
                                "name": "api",
                                "resources": {
                                    "requests": {"cpu": "250m", "memory": "256Mi"},
                                    "limits": {"cpu": "1", "memory": "512Mi"}
                                }
                            }]
                        }
                    }
                },
                "status": {"readyReplicas": 2, "availableReplicas": 2}
            }));
        }
        if path == "/api/v1/namespaces/monitoring/services/prometheus" {
            return Ok(json!({
                "metadata": {"name": "prometheus", "namespace": "monitoring"},
                "spec": {
                    "selector": {"app": "prometheus"},
                    "ports": [{"name": "http", "port": 9090, "protocol": "TCP"}]
                }
            }));
        }
        if path.contains("/label/__name__/values") {
            return Ok(json!({
                "status": "success",
                "data": ["http_server_request_duration_seconds_count"]
            }));
        }
        if path.contains("/api/v1/query?") {
            if path.contains("http_server_request_duration_seconds_count") {
                // OTel semantic convention adapter!
                return Ok(json!({
                    "status": "success",
                    "data": {
                        "resultType": "vector",
                        "result": [
                            {"metric": {"http_request_method": "GET", "http_route": "/api/orders"}, "value": [1700000000, "600"]},
                            {"metric": {"http_request_method": "GET", "http_route": "/api/catalog"}, "value": [1700000000, "400"]},
                            {"metric": {"http_request_method": "GET", "http_route": "/healthz"}, "value": [1700000000, "9999"]},
                            {"metric": {"http_request_method": "POST", "http_route": "/api/orders"}, "value": [1700000000, "500"]}
                        ]
                    }
                }));
            }
            return Ok(
                json!({"status": "success", "data": {"resultType": "vector", "result": []}}),
            );
        }
        if path.contains("/api/v1/query_range?") {
            let qs = path.split('?').nth(1).unwrap_or("");
            let mut start = 0_i64;
            let mut end = 0_i64;
            let mut step = 30_i64;
            for pair in qs.split('&') {
                let mut kv = pair.splitn(2, '=');
                match (kv.next(), kv.next()) {
                    (Some("start"), Some(v)) => start = v.parse().unwrap_or(0),
                    (Some("end"), Some(v)) => end = v.parse().unwrap_or(0),
                    (Some("step"), Some(v)) => step = v.parse().unwrap_or(30),
                    _ => {}
                }
            }
            let count = ((end - start) / step + 1) as usize;
            if path.contains("container_cpu_usage_seconds_total")
                || path.contains("container_memory_working_set_bytes")
            {
                let m_vals: Vec<Value> = (0..count)
                    .map(|i| {
                        let v = if path.contains("memory") {
                            "134217728"
                        } else {
                            "0.18"
                        };
                        json!([start + i as i64 * step, v])
                    })
                    .collect();
                return Ok(
                    json!({"status": "success", "data": {"resultType": "matrix", "result": [{"metric": {"namespace": "payments", "pod": "checkout-api-abc", "container": "api"}, "values": m_vals}]}}),
                );
            }
            if path.contains("kube_deployment_spec_replicas") {
                let exp_vals: Vec<Value> = (0..count)
                    .map(|i| json!([start + i as i64 * step, "1"]))
                    .collect();
                return Ok(
                    json!({"status": "success", "data": {"resultType": "matrix", "result": [{"metric": {"namespace": "payments"}, "values": exp_vals}]}}),
                );
            }
            if path.contains("kube_pod_owner") {
                let one_vals: Vec<Value> = (0..count)
                    .map(|i| json!([start + i as i64 * step, "1"]))
                    .collect();
                return Ok(
                    json!({"status": "success", "data": {"resultType": "matrix", "result": [{"metric": {"namespace": "payments", "pod": "checkout-api-abc"}, "values": one_vals}]}}),
                );
            }
            return Ok(
                json!({"status": "success", "data": {"resultType": "matrix", "result": []}}),
            );
        }
        Ok(json!({"status": "success", "data": {"resultType": "matrix", "result": []}}))
    };

    let (cfg, raw) = collect_with(&args, mock_get).unwrap();
    let summary = analyze_l0(&cfg, &raw);
    assert_eq!(summary["source"], "prometheus-live");
    let shares = summary["diagnostics"]["read_endpoint_shares"]
        .as_array()
        .unwrap();
    assert_eq!(shares.len(), 2);
    assert_eq!(shares[0]["uri"], "/api/orders");
    assert_eq!(shares[0]["suggested_weight"], 60);
    assert_eq!(shares[1]["uri"], "/api/catalog");
    assert_eq!(shares[1]["suggested_weight"], 40);
    let html = render_l0(&summary);
    assert_safe_html(&html);
    assert!(html.contains("/api/orders"));
}

#[test]
fn l1_l2_l3_examples_plan_review_and_safety_gates() {
    let tmp = TempDir::new("plans");

    // L1 example contains 3 scenarios: browse (ready), detail (review), sync-status (blocked) -> overall blocked (exit 3)
    let l1_out = tmp.path().join("l1");
    let code_l1 = run_from_args([
        "lc",
        "plan",
        "--spec",
        repo_root()
            .join("examples/l1.1-plan.example.json")
            .to_str()
            .unwrap(),
        "--out",
        l1_out.to_str().unwrap(),
    ]);
    assert_eq!(code_l1, 3);
    let l1_plan = read_json_file(&l1_out.join("plan.json"));
    assert_eq!(l1_plan["status"], "blocked");
    assert_eq!(l1_plan["scenarios"][0]["status"], "ready");
    assert_eq!(l1_plan["scenarios"][1]["status"], "review");
    assert_eq!(l1_plan["scenarios"][2]["status"], "blocked");

    for (name, rel, expected_level) in [
        ("l1-mix", "examples/l1-weighted-mix.example.json", "L1"),
        ("l2", "examples/l2-write-plan.example.json", "L2"),
        ("l3", "examples/l3-chain-plan.example.json", "L3"),
    ] {
        let out = tmp.path().join(name);
        let spec_path = repo_root().join(rel);
        let code = run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ]);
        assert_eq!(code, 0, "plan failed for {rel}");
        let plan = read_json_file(&out.join("plan.json"));
        assert_eq!(plan["status"], "ready");
        assert_eq!(plan["level"].as_str().unwrap_or("L1"), expected_level);
    }

    // Security gates: raw credential header rejected; non-LC_ env rejected; L2 shared db rejected; L3 <2 real_isolated rejected
    let mut bad_l1 = read_json_file(&repo_root().join("examples/l1.1-plan.example.json"));
    bad_l1["scenarios"][0]["headers"] = json!({"Authorization": "Bearer secret"});
    assert!(validate_spec_doc(&bad_l1).is_err());

    // Step-level static/template headers reject credentials in header names or values
    let mut bad_step_hdr = read_json_file(&repo_root().join("examples/l2-write-plan.example.json"));
    bad_step_hdr["scenarios"][0]["steps"][0]["headers"] = json!({"Authorization": "Bearer abc"});
    assert!(validate_spec_doc(&bad_step_hdr).is_err());
    bad_step_hdr["scenarios"][0]["steps"][0]["headers"] = json!({"X-Custom": "Bearer leak"});
    assert!(validate_spec_doc(&bad_step_hdr).is_err());
    bad_step_hdr["scenarios"][0]["steps"][0]["headers"] = json!({"X-Api-Token": "plain"});
    assert!(validate_spec_doc(&bad_step_hdr).is_err());

    // Normal business body fields like `description` / `subscription` are allowed,
    // while token-matched script/eval fields remain forbidden.
    let mut desc_body = read_json_file(&repo_root().join("examples/l2-write-plan.example.json"));
    desc_body["scenarios"][0]["steps"][0]["body"]["description"] = json!("lc-run:{{run_id}}");
    assert!(validate_spec_doc(&desc_body).is_ok());
    desc_body["scenarios"][0]["steps"][0]["body"]["inlineScript"] = json!("alert(1)");
    assert!(validate_spec_doc(&desc_body).is_err());

    let mut bad_env = read_json_file(&repo_root().join("examples/l1.1-plan.example.json"));
    bad_env["scenarios"][0]["headers_from_env"] = json!({"Authorization": "AWS_SECRET_KEY"});
    assert!(validate_spec_doc(&bad_env).is_err());

    let mut good_env = read_json_file(&repo_root().join("examples/l1.1-plan.example.json"));
    good_env["scenarios"] = json!([good_env["scenarios"][0].clone()]);
    good_env["scenarios"][0]["headers_from_env"] = json!({"Authorization": "LC_API_TOKEN"});
    let rev = review_plan(&validate_spec_doc(&good_env).unwrap()).unwrap();
    assert_eq!(rev["status"], "ready");

    let mut bad_l2 = read_json_file(&repo_root().join("examples/l2-write-plan.example.json"));
    bad_l2["isolation"]["dependencies"]["database"] = json!("shared");
    let rev_l2 = review_plan(&validate_spec_doc(&bad_l2).unwrap()).unwrap();
    assert_eq!(rev_l2["status"], "blocked");

    let mut bad_l3 = read_json_file(&repo_root().join("examples/l3-chain-plan.example.json"));
    bad_l3["chain"]["services"][1]["mode"] = json!("mock");
    let rev_l3 = review_plan(&validate_spec_doc(&bad_l3).unwrap()).unwrap();
    assert_eq!(rev_l3["status"], "blocked");
}

async fn spawn_server<F, Fut>(handler: F) -> (SocketAddr, tokio::task::JoinHandle<()>)
where
    F: Fn(Request<hyper::body::Incoming>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Response<Full<Bytes>>> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handler = Arc::new(handler);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let h = Arc::clone(&handler);
            tokio::spawn(async move {
                let io = TokioIo::new(stream);
                let svc = service_fn(move |req| {
                    let h = Arc::clone(&h);
                    async move { Ok::<_, std::convert::Infallible>(h(req).await) }
                });
                let _ = http1::Builder::new().serve_connection(io, svc).await;
            });
        }
    });
    (addr, handle)
}

fn json_resp(status: StatusCode, body: Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap()
}

#[test]
fn l1_native_engine_weighted_mix_and_runtime_auth_headers_e2e() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let saw_auth = Arc::new(AtomicUsize::new(0));
    let saw_auth_c = Arc::clone(&saw_auth);
    let (addr, server_handle) = rt.block_on(spawn_server(move |req| {
        let saw = Arc::clone(&saw_auth_c);
        async move {
            let path = req.uri().path().to_string();
            let auth = req
                .headers()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            if auth == "Bearer secret-ephemeral-token-999" {
                saw.fetch_add(1, Ordering::SeqCst);
            }
            if path == "/api/slow" {
                tokio::time::sleep(Duration::from_millis(25)).await;
                return json_resp(StatusCode::OK, json!({"ok": true, "kind": "slow"}));
            }
            if path == "/api/mid" {
                tokio::time::sleep(Duration::from_millis(8)).await;
                return json_resp(StatusCode::OK, json!({"ok": true, "kind": "mid"}));
            }
            json_resp(StatusCode::OK, json!({"ok": true, "kind": "fast"}))
        }
    }));

    let tmp = TempDir::new("l1-weighted");
    let spec_path = tmp.path().join("spec.json");
    write_json_file(
        &spec_path,
        &json!({
            "schema": 1,
            "target": {"service": "catalog", "environment": "local-test", "revision": "r1"},
            "load": {
                "iterations_per_second": 10,
                "duration_seconds": 2,
                "max_total_requests": 100,
                "max_concurrency": 10,
                "retries": 0,
                "redirects": 0
            },
            "scenarios": [{
                "name": "weighted-read",
                "selection": "weighted",
                "headers_from_env": {"Authorization": "LC_TEST_AUTH_HEADER"},
                "steps": [
                    {
                        "name": "fast", "method": "GET", "path": "/api/fast", "effect": "read", "weight": 60,
                        "assertions": [{"kind": "status", "equals": 200}, {"kind": "json_value", "path": "$.ok", "equals": true}]
                    },
                    {
                        "name": "mid", "method": "GET", "path": "/api/mid", "effect": "read", "weight": 30,
                        "assertions": [{"kind": "status", "equals": 200}, {"kind": "json_value", "path": "$.ok", "equals": true}]
                    },
                    {
                        "name": "slow", "method": "GET", "path": "/api/slow", "effect": "read", "weight": 10,
                        "assertions": [{"kind": "status", "equals": 200}, {"kind": "json_value", "path": "$.ok", "equals": true}]
                    }
                ]
            }]
        }),
    );

    let plan_dir = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap()
        ]),
        0
    );

    // Missing env var must fail cleanly with exit 2
    std::env::remove_var("LC_TEST_AUTH_HEADER");
    let run_fail_dir = tmp.path().join("run-missing-env");
    let base_url = format!("http://{addr}");
    assert_eq!(
        run_from_args([
            "lc",
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "weighted-read",
            "--base-url",
            &base_url,
            "--out",
            run_fail_dir.to_str().unwrap(),
        ]),
        2
    );

    // Set secret env var and run
    std::env::set_var("LC_TEST_AUTH_HEADER", "Bearer secret-ephemeral-token-999");
    let run_dir = tmp.path().join("run-ok");
    let code = run_from_args([
        "lc",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "weighted-read",
        "--base-url",
        &base_url,
        "--out",
        run_dir.to_str().unwrap(),
    ]);
    std::env::remove_var("LC_TEST_AUTH_HEADER");
    server_handle.abort();

    assert_eq!(code, 0);
    assert_eq!(saw_auth.load(Ordering::SeqCst), 20);

    // Secret MUST NEVER appear on disk!
    let exec_text = fs::read_to_string(run_dir.join("execution.json")).unwrap();
    let metrics_text = fs::read_to_string(run_dir.join("metrics.json")).unwrap();
    assert!(!exec_text.contains("secret-ephemeral-token-999"));
    assert!(!metrics_text.contains("secret-ephemeral-token-999"));

    let exec: Value = serde_json::from_str(&exec_text).unwrap();
    assert_eq!(exec["status"], "passed");
    assert_eq!(exec["engine"], "loadcompass-native-rust");
    assert_eq!(exec["summary"]["actual_requests"], 20);
    assert_eq!(exec["summary"]["business_ok_requests"], 20);
    assert!(exec["summary"]["timing_breakdown_ms"]["waiting"]["p95"]
        .as_f64()
        .is_some());

    // Exact 60/30/10 smooth-weighted counts over 20 iterations -> 12 / 6 / 2!
    let by_step = exec["summary"]["by_step"].as_array().unwrap();
    let counts: HashMap<&str, i64> = by_step
        .iter()
        .map(|s| (s["name"].as_str().unwrap(), s["requests"].as_i64().unwrap()))
        .collect();
    assert_eq!(counts["fast"], 12);
    assert_eq!(counts["mid"], 6);
    assert_eq!(counts["slow"], 2);

    // Diagnose & render HTML report
    let diag = diagnose_run(&run_dir.join("execution.json"), None, None, None).unwrap();
    let html = render_diagnosis(&diag, Some(&serde_json::from_str(&metrics_text).unwrap()));
    assert_safe_html(&html);
    assert!(html.contains(r#"<html lang="en">"#));
    assert!(html.contains("Per-Endpoint Traffic &amp; Latency Breakdown"));
    assert!(html.contains("slow"));
}

#[test]
fn l1_native_engine_guard_stops_on_error_rate_and_stop_file() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let (addr, server_handle) = rt.block_on(spawn_server(|_req| async move {
        json_resp(StatusCode::INTERNAL_SERVER_ERROR, json!({"ok": false}))
    }));

    let tmp = TempDir::new("l1-guards");
    let spec_path = tmp.path().join("spec.json");
    write_json_file(
        &spec_path,
        &json!({
            "schema": 1,
            "target": {"service": "broken-api", "environment": "local-test", "revision": "r1"},
            "load": {
                "iterations_per_second": 20,
                "duration_seconds": 10,
                "max_total_requests": 300,
                "max_concurrency": 10,
                "retries": 0,
                "redirects": 0
            },
            "scenarios": [{
                "name": "err-check",
                "steps": [{
                    "name": "hit",
                    "method": "GET",
                    "path": "/fail",
                    "effect": "read",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "json_value", "path": "$.ok", "equals": true}
                    ]
                }]
            }]
        }),
    );
    let plan_dir = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap()
        ]),
        0
    );

    let run_dir = tmp.path().join("run-err");
    let base_url = format!("http://{addr}");
    let code = run_from_args([
        "lc",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "err-check",
        "--base-url",
        &base_url,
        "--max-error-rate",
        "0.2",
        "--poll-interval",
        "0.1",
        "--out",
        run_dir.to_str().unwrap(),
    ]);
    assert_eq!(code, 5);
    let exec = read_json_file(&run_dir.join("execution.json"));
    assert_eq!(exec["status"], "stopped");
    assert_eq!(exec["reason"], "error_rate");

    // Test stop-file immediate stop
    let stop_file = tmp.path().join("STOP");
    fs::write(&stop_file, "stop").unwrap();
    let run_stop_dir = tmp.path().join("run-stop");
    let code2 = run_from_args([
        "lc",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "err-check",
        "--base-url",
        &base_url,
        "--stop-file",
        stop_file.to_str().unwrap(),
        "--poll-interval",
        "0.05",
        "--out",
        run_stop_dir.to_str().unwrap(),
    ]);
    server_handle.abort();
    assert_eq!(code2, 5);
    let exec2 = read_json_file(&run_stop_dir.join("execution.json"));
    assert_eq!(exec2["reason"], "stop_file");
}

#[test]
fn l2_async_lifecycle_normal_and_misrouting_abort_and_fake_202() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let jobs: Arc<Mutex<HashMap<String, (String, u32)>>> = Arc::new(Mutex::new(HashMap::new()));
    let reject_unmarked = Arc::new(AtomicBool::new(true));
    let fail_terminal = Arc::new(AtomicBool::new(false));
    let submit_count = Arc::new(AtomicUsize::new(0));
    let seen_idem_keys: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let j_c = Arc::clone(&jobs);
    let r_c = Arc::clone(&reject_unmarked);
    let f_c = Arc::clone(&fail_terminal);
    let s_c = Arc::clone(&submit_count);
    let ik_c = Arc::clone(&seen_idem_keys);

    let (addr, server_handle) = rt.block_on(spawn_server(move |req| {
        let j = Arc::clone(&j_c);
        let r = Arc::clone(&r_c);
        let f = Arc::clone(&f_c);
        let s = Arc::clone(&s_c);
        let ik = Arc::clone(&ik_c);
        async move {
            let method = req.method().as_str().to_string();
            let path = req.uri().path().to_string();
            let marker = req
                .headers()
                .get("x-loadcompass-run")
                .and_then(|v| v.to_str().ok())
                .map(String::from);
            let idem = req
                .headers()
                .get("idempotency-key")
                .and_then(|v| v.to_str().ok())
                .map(String::from);

            if method == "POST" && path == "/jobs" {
                if let Some(ref k) = idem {
                    ik.lock().unwrap().push(k.clone());
                }
                if marker.is_none() {
                    if r.load(Ordering::SeqCst) {
                        return json_resp(
                            StatusCode::FORBIDDEN,
                            json!({"error": "missing isolation header"}),
                        );
                    }
                    return json_resp(StatusCode::ACCEPTED, json!({"id": "leaked"}));
                }
                let Some(ref key) = idem else {
                    return json_resp(
                        StatusCode::BAD_REQUEST,
                        json!({"error": "missing Idempotency-Key"}),
                    );
                };
                assert!(key.starts_with("lc-"));
                assert!(!key.contains("{{"));
                let id = format!("job-{}", s.fetch_add(1, Ordering::SeqCst) + 1);
                j.lock().unwrap().insert(id.clone(), (marker.unwrap(), 0));
                return json_resp(StatusCode::ACCEPTED, json!({"id": id, "status": "queued"}));
            }
            if method == "GET" && path.starts_with("/jobs/runs/") && path.ends_with("/count") {
                let run_id = path
                    .trim_start_matches("/jobs/runs/")
                    .trim_end_matches("/count");
                let rem = j
                    .lock()
                    .unwrap()
                    .values()
                    .filter(|(rid, _)| rid == run_id)
                    .count();
                return json_resp(StatusCode::OK, json!({"remaining": rem}));
            }
            if method == "DELETE" && path.starts_with("/jobs/runs/") {
                let run_id = path.trim_start_matches("/jobs/runs/");
                j.lock().unwrap().retain(|_, (rid, _)| rid != run_id);
                return json_resp(StatusCode::OK, json!({"cleaned": true}));
            }
            if method == "GET" && path.starts_with("/jobs/") {
                let id = path.trim_start_matches("/jobs/").to_string();
                let mut map = j.lock().unwrap();
                if let Some(entry) = map.get_mut(&id) {
                    entry.1 += 1;
                    if f.load(Ordering::SeqCst) {
                        return json_resp(StatusCode::OK, json!({"id": id, "status": "failed"}));
                    }
                    return json_resp(StatusCode::OK, json!({"id": id, "status": "completed"}));
                }
                return json_resp(StatusCode::NOT_FOUND, json!({"error": "not found"}));
            }
            json_resp(StatusCode::NOT_FOUND, json!({}))
        }
    }));

    let tmp = TempDir::new("l2-e2e");
    let spec_path = tmp.path().join("l2.json");
    let mut spec = read_json_file(&repo_root().join("examples/l2-write-plan.example.json"));
    spec["load"]["iterations_per_second"] = json!(5);
    spec["load"]["duration_seconds"] = json!(2);
    spec["load"]["max_concurrency"] = json!(5);
    spec["load"]["drain_timeout_seconds"] = json!(10);
    spec["scenarios"][0]["steps"][0]["poll"]["interval_ms"] = json!(50);
    write_json_file(&spec_path, &spec);

    let plan_dir = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap()
        ]),
        0
    );
    let base_url = format!("http://{addr}");

    // 1. Normal L2 run
    let run_ok = tmp.path().join("run-ok");
    let code = run_from_args([
        "lc",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "async-job-lifecycle",
        "--base-url",
        &base_url,
        "--out",
        run_ok.to_str().unwrap(),
    ]);
    assert_eq!(code, 0);
    let exec_ok = read_json_file(&run_ok.join("execution.json"));
    assert_eq!(exec_ok["status"], "passed");
    assert_eq!(exec_ok["l2_lifecycle"]["misrouting_probe"]["passed"], true);
    assert_eq!(exec_ok["l2_lifecycle"]["drain"]["drained_cleanly"], true);
    assert_eq!(exec_ok["l2_lifecycle"]["cleanup"]["passed"], true);
    assert_eq!(exec_ok["l2_lifecycle"]["residue_check"]["passed"], true);
    assert_eq!(exec_ok["l2_lifecycle"]["residue_check"]["remaining"], 0);
    assert_eq!(exec_ok["summary"]["l2_metrics"]["terminal_ok"], 10);
    {
        let keys = seen_idem_keys.lock().unwrap();
        assert!(keys.iter().any(|k| k == "lc-misrouting-probe-probe"));
        let uniq: std::collections::HashSet<&String> = keys.iter().collect();
        assert_eq!(uniq.len(), keys.len());
        assert_eq!(keys.len(), 11);
    }

    // 2. Misrouting probe fails -> ZERO traffic sent!
    let before = submit_count.load(Ordering::SeqCst);
    reject_unmarked.store(false, Ordering::SeqCst);
    let run_mis = tmp.path().join("run-mis");
    let code_mis = run_from_args([
        "lc",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "async-job-lifecycle",
        "--base-url",
        &base_url,
        "--out",
        run_mis.to_str().unwrap(),
    ]);
    assert_eq!(code_mis, 4);
    assert_eq!(submit_count.load(Ordering::SeqCst), before);
    let diag_mis = diagnose_run(&run_mis.join("execution.json"), None, None, None).unwrap();
    assert_eq!(diag_mis["verdict"], "invalid_measurement");
    assert!(diag_mis["counterexamples"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["code"] == "MISROUTING_PROBE_FAILED"));

    // 3. Fake-202 terminal failure -> triggers --max-terminal-failure-rate & runs cleanup!
    reject_unmarked.store(true, Ordering::SeqCst);
    fail_terminal.store(true, Ordering::SeqCst);
    let run_f202 = tmp.path().join("run-f202");
    let code_f202 = run_from_args([
        "lc",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "async-job-lifecycle",
        "--base-url",
        &base_url,
        "--max-terminal-failure-rate",
        "0.1",
        "--poll-interval",
        "0.05",
        "--out",
        run_f202.to_str().unwrap(),
    ]);
    server_handle.abort();
    assert_eq!(code_f202, 5);
    let exec_f202 = read_json_file(&run_f202.join("execution.json"));
    assert_eq!(exec_f202["reason"], "terminal_failure_rate");
    assert_eq!(exec_f202["l2_lifecycle"]["cleanup"]["passed"], true);
    assert_eq!(exec_f202["l2_lifecycle"]["residue_check"]["passed"], true);
    let diag_f202 = diagnose_run(&run_f202.join("execution.json"), None, None, None).unwrap();
    assert_eq!(diag_f202["verdict"], "threshold_breached");
    assert!(diag_f202["counterexamples"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["code"] == "SUBMIT_OK_TERMINAL_FAILED"));
    let html_f202 = render_diagnosis(&diag_f202, None);
    assert_safe_html(&html_f202);
    assert!(html_f202.contains("L2 Isolated Write &amp; Async Lifecycle Verification"));
}

#[test]
fn l3_full_chain_e2e_pinpoints_bottleneck_hop_and_late_callback_guard() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let traces_by_run: Arc<Mutex<HashMap<String, Vec<Value>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let reject_late_cb = Arc::new(AtomicBool::new(true));

    let t_c = Arc::clone(&traces_by_run);
    let cb_c = Arc::clone(&reject_late_cb);
    let (addr, server_handle) = rt.block_on(spawn_server(move |req| {
        let traces = Arc::clone(&t_c);
        let r_cb = Arc::clone(&cb_c);
        async move {
            let method = req.method().as_str().to_string();
            let path = req.uri().path().to_string();
            let marker = req.headers().get("x-loadcompass-run").and_then(|v| v.to_str().ok()).map(String::from);
            let trace_id = req.headers().get("x-loadcompass-trace").and_then(|v| v.to_str().ok()).map(String::from);
            let _body = req.into_body().collect().await.ok();

            if method == "POST" && path == "/orders" {
                let Some(run_id) = marker else {
                    return json_resp(StatusCode::FORBIDDEN, json!({"error": "missing marker"}));
                };
                let tid = trace_id.unwrap_or_else(|| "missing".into());
                let order_id = format!("ord-{tid}");
                traces.lock().unwrap().entry(run_id).or_default().push(json!({
                    "trace_id": tid,
                    "status": "completed",
                    "total_ms": 215.0,
                    "retries": 0,
                    "duplicate_deliveries": 0,
                    "late_callbacks_rejected": 1,
                    "marker_missing_rejected": 0,
                    "consumer_restarts": 0,
                    "hops": [
                        {"service": "order-gateway", "kind": "http", "duration_ms": 15.0, "status": "ok"},
                        {"service": "fulfillment-worker", "kind": "queue", "duration_ms": 185.0, "status": "ok"},
                        {"service": "payment-notifier", "kind": "callback", "duration_ms": 15.0, "status": "ok"}
                    ]
                }));
                return json_resp(StatusCode::ACCEPTED, json!({"id": order_id, "status": "accepted"}));
            }
            if method == "POST" && path == "/callbacks/unknown-trace" {
                if r_cb.load(Ordering::SeqCst) {
                    return json_resp(StatusCode::NOT_FOUND, json!({"rejected": true}));
                }
                return json_resp(StatusCode::OK, json!({"accepted": true}));
            }
            if method == "GET" && path.starts_with("/orders/runs/") && path.ends_with("/count") {
                let run_id = path.trim_start_matches("/orders/runs/").trim_end_matches("/count");
                let rem = traces.lock().unwrap().get(run_id).map(|v| v.len()).unwrap_or(0);
                return json_resp(StatusCode::OK, json!({"remaining": rem}));
            }
            if method == "DELETE" && path.starts_with("/orders/runs/") {
                let run_id = path.trim_start_matches("/orders/runs/");
                traces.lock().unwrap().remove(run_id);
                return json_resp(StatusCode::OK, json!({"cleaned": true}));
            }
            if method == "GET" && path.starts_with("/orders/") {
                return json_resp(StatusCode::OK, json!({"status": "completed"}));
            }
            if method == "GET" && path.starts_with("/traces/runs/") {
                let run_id = path.trim_start_matches("/traces/runs/");
                let list = traces.lock().unwrap().get(run_id).cloned().unwrap_or_default();
                return json_resp(StatusCode::OK, json!({"traces": list}));
            }
            json_resp(StatusCode::NOT_FOUND, json!({}))
        }
    }));

    let tmp = TempDir::new("l3-e2e");
    let spec_path = tmp.path().join("l3.json");
    let mut spec = read_json_file(&repo_root().join("examples/l3-chain-plan.example.json"));
    spec["load"]["iterations_per_second"] = json!(5);
    spec["load"]["duration_seconds"] = json!(2);
    spec["load"]["max_concurrency"] = json!(5);
    spec["load"]["drain_timeout_seconds"] = json!(10);
    spec["chain"]["environment_diffs"] = json!(["<script>alert(1)</script> vs prod 3AZ"]);
    write_json_file(&spec_path, &spec);

    let plan_dir = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap()
        ]),
        0
    );
    let base_url = format!("http://{addr}");

    let run_dir = tmp.path().join("run-l3");
    let code = run_from_args([
        "lc",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "order-to-fulfillment-chain",
        "--base-url",
        &base_url,
        "--out",
        run_dir.to_str().unwrap(),
    ]);
    assert_eq!(code, 0);

    let diag = diagnose_run(&run_dir.join("execution.json"), None, None, None).unwrap();
    let ca = &diag["facts"]["chain_analysis"];
    assert_eq!(ca["total_traces"], 10);
    assert_eq!(ca["bottleneck_hop"]["service"], "fulfillment-worker");
    assert!(diag["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["code"] == "CHAIN_HOP_BOTTLENECK"));

    let html = render_diagnosis(&diag, None);
    assert_safe_html(&html);
    assert!(html.contains("L3 Multi-Service Chain Attribution"));
    assert!(html.contains("fulfillment-worker"));
    // XSS payload in environment_diffs MUST be escaped!
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));

    // Late-callback probe failure aborts before traffic!
    reject_late_cb.store(false, Ordering::SeqCst);
    let run_late_fail = tmp.path().join("run-late-fail");
    let code2 = run_from_args([
        "lc",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "order-to-fulfillment-chain",
        "--base-url",
        &base_url,
        "--out",
        run_late_fail.to_str().unwrap(),
    ]);
    server_handle.abort();
    assert_eq!(code2, 4);
    let diag2 = diagnose_run(&run_late_fail.join("execution.json"), None, None, None).unwrap();
    assert!(diag2["counterexamples"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["code"] == "LATE_CALLBACK_PROBE_FAILED"));
}

#[test]
fn l1_4_and_l1_5_synthetic_examples_end_to_end() {
    let tmp = TempDir::new("l14-l15");
    let l14 = repo_root().join("examples/l1.4-synthetic");
    let diag_out = tmp.path().join("diag");
    let code = run_from_args([
        "lc",
        "diagnose",
        "--execution",
        l14.join("execution.json").to_str().unwrap(),
        "--service",
        l14.join("service-summary.json").to_str().unwrap(),
        "--dependencies",
        l14.join("dependencies.json").to_str().unwrap(),
        "--criteria",
        l14.join("criteria.json").to_str().unwrap(),
        "--out",
        diag_out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0);
    let diag = read_json_file(&diag_out.join("diagnosis.json"));
    assert_eq!(diag["verdict"], "verified_lower_bound");
    assert!(
        diag["capacity_lower_bound"]["requests_per_second"]
            .as_f64()
            .unwrap()
            > 0.0
    );

    let rep_out = tmp.path().join("rep");
    assert_eq!(
        run_from_args([
            "lc",
            "report",
            "--diagnosis",
            diag_out.join("diagnosis.json").to_str().unwrap(),
            "--metrics",
            l14.join("metrics.json").to_str().unwrap(),
            "--out",
            rep_out.to_str().unwrap(),
        ]),
        0
    );
    let rep_html = fs::read_to_string(rep_out.join("report.html")).unwrap();
    assert_safe_html(&rep_html);

    // L1.5 compare: bundled baseline vs candidate (check comparability + regression)
    let l15 = repo_root().join("examples/l1.5-synthetic");
    let cmp_bundled = tmp.path().join("cmp-bundled");
    let c_b = run_from_args([
        "lc",
        "compare",
        "--baseline",
        l15.join("baseline-diagnosis.json").to_str().unwrap(),
        "--candidate",
        l15.join("candidate-diagnosis.json").to_str().unwrap(),
        "--baseline-meta",
        l15.join("baseline-meta.json").to_str().unwrap(),
        "--candidate-meta",
        l15.join("candidate-meta.json").to_str().unwrap(),
        "--criteria",
        l15.join("regression-criteria.json").to_str().unwrap(),
        "--out",
        cmp_bundled.to_str().unwrap(),
    ]);
    let bundled_json = read_json_file(&cmp_bundled.join("comparison.json"));
    assert_eq!(bundled_json["comparability"]["comparable"], true);
    assert!(matches!(c_b, 0 | 3));
    assert_safe_html(&fs::read_to_string(cmp_bundled.join("report.html")).unwrap());

    // Self-compare with meta -> no_regression (exit 0)
    let cmp_ok = tmp.path().join("cmp-ok");
    let c1 = run_from_args([
        "lc",
        "compare",
        "--baseline",
        l15.join("baseline-diagnosis.json").to_str().unwrap(),
        "--candidate",
        l15.join("baseline-diagnosis.json").to_str().unwrap(),
        "--baseline-meta",
        l15.join("baseline-meta.json").to_str().unwrap(),
        "--candidate-meta",
        l15.join("baseline-meta.json").to_str().unwrap(),
        "--out",
        cmp_ok.to_str().unwrap(),
    ]);
    assert_eq!(c1, 0);

    // Without meta -> not_comparable (exit 3)
    let cmp_nc = tmp.path().join("cmp-nc");
    let c2 = run_from_args([
        "lc",
        "compare",
        "--baseline",
        l15.join("baseline-diagnosis.json").to_str().unwrap(),
        "--candidate",
        l15.join("baseline-diagnosis.json").to_str().unwrap(),
        "--out",
        cmp_nc.to_str().unwrap(),
    ]);
    assert_eq!(c2, 3);
    assert_eq!(
        read_json_file(&cmp_nc.join("comparison.json"))["verdict"],
        "not_comparable"
    );

    // Without meta + --allow-unverified-scale -> no_regression (exit 0)
    let cmp_allow = compare_diagnoses(
        &l15.join("baseline-diagnosis.json"),
        &l15.join("baseline-diagnosis.json"),
        None,
        None,
        None,
        true,
    )
    .unwrap();
    assert_eq!(cmp_allow["verdict"], "no_regression");
    assert_safe_html(&render_comparison(&cmp_allow));

    // Regressed candidate (elevated P95 latency) -> exit 3, verdict = regressed
    let mut reg_cand = read_json_file(&l15.join("baseline-diagnosis.json"));
    reg_cand["target"]["revision"] = json!("v2-slow");
    reg_cand["facts"]["latency_ms"]["p95"] = json!(500.0);
    let reg_cand_path = tmp.path().join("reg-cand.json");
    write_json_file(&reg_cand_path, &reg_cand);
    let cmp_reg = tmp.path().join("cmp-reg");
    let c3 = run_from_args([
        "lc",
        "compare",
        "--baseline",
        l15.join("baseline-diagnosis.json").to_str().unwrap(),
        "--candidate",
        reg_cand_path.to_str().unwrap(),
        "--baseline-meta",
        l15.join("baseline-meta.json").to_str().unwrap(),
        "--candidate-meta",
        l15.join("baseline-meta.json").to_str().unwrap(),
        "--out",
        cmp_reg.to_str().unwrap(),
    ]);
    assert_eq!(c3, 3);
    assert_eq!(
        read_json_file(&cmp_reg.join("comparison.json"))["verdict"],
        "regressed"
    );
}

#[test]
fn l1_p95_latency_guard_and_remote_nonprod_gate() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let (addr, server_handle) = rt.block_on(spawn_server(|_req| async move {
        tokio::time::sleep(Duration::from_millis(35)).await;
        json_resp(StatusCode::OK, json!({"ok": true}))
    }));

    let tmp = TempDir::new("l1-p95-remote");
    let spec_path = tmp.path().join("spec.json");
    write_json_file(
        &spec_path,
        &json!({
            "schema": 1,
            "target": {"service": "slow-api", "environment": "staging", "revision": "r2"},
            "load": {
                "iterations_per_second": 40,
                "duration_seconds": 10,
                "max_total_requests": 500,
                "max_concurrency": 20,
                "retries": 0,
                "redirects": 0
            },
            "scenarios": [{
                "name": "slow-read",
                "steps": [{
                    "name": "query",
                    "method": "GET",
                    "path": "/slow",
                    "effect": "read",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "json_value", "path": "$.ok", "equals": true}
                    ]
                }]
            }]
        }),
    );
    let plan_dir = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap()
        ]),
        0
    );

    // 1. P95 latency guard stops early once >=20 samples exceed 15ms
    let run_p95 = tmp.path().join("run-p95");
    let base_url = format!("http://{addr}");
    let code = run_from_args([
        "lc",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "slow-read",
        "--base-url",
        &base_url,
        "--max-p95-latency-ms",
        "15",
        "--poll-interval",
        "0.1",
        "--out",
        run_p95.to_str().unwrap(),
    ]);
    server_handle.abort();
    assert_eq!(code, 5);
    let exec = read_json_file(&run_p95.join("execution.json"));
    assert_eq!(exec["status"], "stopped");
    assert_eq!(exec["reason"], "latency_p95");

    // 2. Remote host without --allow-remote-host -> rejected (exit 2)
    let r1 = tmp.path().join("r1");
    assert_eq!(
        run_from_args([
            "lc",
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "slow-read",
            "--base-url",
            "https://staging.example.test",
            "--out",
            r1.to_str().unwrap(),
        ]),
        2
    );

    // 3. Remote host with --allow-remote-host but missing stop guards (non-dry-run) -> rejected (exit 2)
    let r2 = tmp.path().join("r2");
    assert_eq!(
        run_from_args([
            "lc",
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "slow-read",
            "--base-url",
            "https://staging.example.test",
            "--allow-remote-host",
            "staging.example.test",
            "--out",
            r2.to_str().unwrap(),
        ]),
        2
    );

    // 4. Remote dry-run with matching --allow-remote-host -> allowed (exit 0, zero network)
    let r3 = tmp.path().join("r3");
    assert_eq!(
        run_from_args([
            "lc",
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "slow-read",
            "--base-url",
            "https://staging.example.test",
            "--allow-remote-host",
            "staging.example.test",
            "--dry-run",
            "--out",
            r3.to_str().unwrap(),
        ]),
        0
    );
    assert_eq!(
        read_json_file(&r3.join("execution.json"))["status"],
        "dry-run"
    );
}

#[test]
fn l0_observe_offline_snapshot_and_range_exports() {
    let tmp = TempDir::new("observe");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let cfg_path = tmp.path().join("cfg.json");
    write_json_file(
        &cfg_path,
        &json!({
            "service": "billing",
            "environment": "staging",
            "revision": "v3",
            "namespace": "payments",
            "container": "app",
            "pods": ["billing-0", "billing-1"],
            "cpu_limit_cores": 1.0,
            "memory_limit_mib": 512.0
        }),
    );
    write_json_file(
        &data_dir.join("metrics.json"),
        &json!({
            "apiVersion": "metrics.k8s.io/v1beta1",
            "kind": "PodMetricsList",
            "items": [
                {
                    "metadata": {"name": "billing-0", "namespace": "payments"},
                    "timestamp": "2026-01-01T00:00:00Z",
                    "window": "30s",
                    "containers": [{"name": "app", "usage": {"cpu": "250m", "memory": "128Mi"}}]
                },
                {
                    "metadata": {"name": "billing-1", "namespace": "payments"},
                    "timestamp": "2026-01-01T00:00:00Z",
                    "window": "30s",
                    "containers": [{"name": "app", "usage": {"cpu": "300m", "memory": "256Mi"}}]
                }
            ]
        }),
    );
    let out = tmp.path().join("obs-out");
    let code = run_from_args([
        "lc",
        "observe",
        "--config",
        cfg_path.to_str().unwrap(),
        "--data",
        data_dir.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0);
    let summary = read_json_file(&out.join("summary.json"));
    assert_eq!(summary["source"], "kubernetes-snapshot");
    assert_eq!(summary["replicas"].as_array().unwrap().len(), 2);
    assert_safe_html(&fs::read_to_string(out.join("report.html")).unwrap());
}

#[test]
fn i18n_en_default_zh_flag_and_zero_chinese_outside_i18n_rs() {
    // 1. Guarantee zero Chinese characters in src/*.rs except src/i18n.rs
    let src_dir = repo_root().join("src");
    fn check_dir(dir: &Path) {
        for entry in fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                check_dir(&p);
            } else if p.extension().and_then(|e| e.to_str()) == Some("rs")
                && p.file_name().and_then(|n| n.to_str()) != Some("i18n.rs")
            {
                let text = fs::read_to_string(&p).unwrap();
                assert!(
                    !text.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                    "unexpected Chinese character found in {}",
                    p.display()
                );
            }
        }
    }
    check_dir(&src_dir);

    // 2. Explicit --lang en / --lang zh overrides environment and OS locale
    let tmp = TempDir::new("i18n");
    let demo_en = tmp.path().join("demo-en");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "demo",
            "--out",
            demo_en.to_str().unwrap()
        ]),
        0
    );
    let en_html = fs::read_to_string(demo_en.join("report.html")).unwrap();
    assert_safe_html(&en_html);
    assert!(en_html.contains(r#"<html lang="en">"#));
    assert!(en_html.contains("Performance Baseline"));

    let demo_zh = tmp.path().join("demo-zh");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "zh",
            "demo",
            "--out",
            demo_zh.to_str().unwrap()
        ]),
        0
    );
    let zh_html = fs::read_to_string(demo_zh.join("report.html")).unwrap();
    assert_safe_html(&zh_html);
    assert!(zh_html.contains(r#"<html lang="zh-CN">"#));
    assert!(zh_html.contains("性能基线"));

    // 3. Pure locale precedence matrix (--lang > LC_LANG > LC_ALL > LC_MESSAGES > LANGUAGE > LANG > OS locale > en)
    use loadcompass::i18n::{resolve_lang_from, Lang};
    assert_eq!(
        resolve_lang_from(
            Some(Lang::En),
            Some("zh"),
            Some("zh_CN.UTF-8"),
            None,
            None,
            Some("zh_CN.UTF-8"),
            Some("zh-Hans-CN")
        ),
        Lang::En
    );
    assert_eq!(
        resolve_lang_from(
            Some(Lang::Zh),
            Some("en"),
            Some("C"),
            None,
            None,
            Some("en_US.UTF-8"),
            Some("en-US")
        ),
        Lang::Zh
    );
    assert_eq!(
        resolve_lang_from(
            None,
            Some("zh"),
            Some("C"),
            None,
            None,
            Some("en_US.UTF-8"),
            Some("en-US")
        ),
        Lang::Zh
    );
    assert_eq!(
        resolve_lang_from(
            None,
            Some("en"),
            Some("zh_CN.UTF-8"),
            None,
            None,
            None,
            Some("zh-Hans-CN")
        ),
        Lang::En
    );
    assert_eq!(
        resolve_lang_from(
            None,
            None,
            Some("C"),
            Some("zh_CN.UTF-8"),
            Some("zh_CN"),
            Some("zh_CN.UTF-8"),
            Some("zh-Hans-CN")
        ),
        Lang::En
    );
    assert_eq!(
        resolve_lang_from(
            None,
            None,
            None,
            Some("zh_CN.UTF-8"),
            None,
            Some("en_US.UTF-8"),
            Some("en-US")
        ),
        Lang::Zh
    );
    assert_eq!(
        resolve_lang_from(
            None,
            None,
            None,
            None,
            Some("zh_CN:en_US"),
            Some("en_US.UTF-8"),
            Some("en-US")
        ),
        Lang::Zh
    );
    assert_eq!(
        resolve_lang_from(
            None,
            None,
            None,
            None,
            None,
            Some("zh_CN.UTF-8"),
            Some("en-US")
        ),
        Lang::Zh
    );
    assert_eq!(
        resolve_lang_from(
            None,
            None,
            None,
            None,
            None,
            Some("en_US.UTF-8"),
            Some("zh-Hans-CN")
        ),
        Lang::En
    );
    // Neutral LANG=UTF-8 or LANG=C.UTF-8 falls through to OS locale (important on macOS)
    assert_eq!(
        resolve_lang_from(
            None,
            None,
            None,
            None,
            None,
            Some("UTF-8"),
            Some("zh-Hans-CN")
        ),
        Lang::Zh
    );
    assert_eq!(
        resolve_lang_from(
            None,
            None,
            None,
            None,
            None,
            Some("C.UTF-8"),
            Some("zh-Hans-CN")
        ),
        Lang::Zh
    );
    assert_eq!(
        resolve_lang_from(None, None, None, None, None, Some("C.UTF-8"), Some("en-US")),
        Lang::En
    );
    assert_eq!(
        resolve_lang_from(None, None, None, None, None, Some("C.UTF-8"), None),
        Lang::En
    );
    assert_eq!(
        resolve_lang_from(None, None, None, None, None, None, None),
        Lang::En
    );

    // 4. Real subprocess verification with isolated locale environment variables
    let lc_bin = env!("CARGO_BIN_EXE_lc");
    let sub_zh = tmp.path().join("sub-zh");
    let st_zh = std::process::Command::new(lc_bin)
        .env_remove("LC_LANG")
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env_remove("LANGUAGE")
        .env("LANG", "zh_CN.UTF-8")
        .args(["demo", "--out", sub_zh.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(st_zh.success());
    assert!(fs::read_to_string(sub_zh.join("report.html"))
        .unwrap()
        .contains(r#"<html lang="zh-CN">"#));

    let sub_en = tmp.path().join("sub-en");
    let st_en = std::process::Command::new(lc_bin)
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env_remove("LANGUAGE")
        .env("LANG", "zh_CN.UTF-8")
        .env("LC_LANG", "en")
        .args(["demo", "--out", sub_en.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(st_en.success());
    assert!(fs::read_to_string(sub_en.join("report.html"))
        .unwrap()
        .contains(r#"<html lang="en">"#));

    let sub_flag = tmp.path().join("sub-flag");
    let st_flag = std::process::Command::new(lc_bin)
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env_remove("LANGUAGE")
        .env("LANG", "en_US.UTF-8")
        .env("LC_LANG", "en")
        .args(["--lang", "zh", "demo", "--out", sub_flag.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(st_flag.success());
    assert!(fs::read_to_string(sub_flag.join("report.html"))
        .unwrap()
        .contains(r#"<html lang="zh-CN">"#));

    let l14 = repo_root().join("examples/l1.4-synthetic");
    let diag_zh = tmp.path().join("diag-zh");
    assert_eq!(
        run_from_args([
            "lc",
            "diagnose",
            "--lang",
            "zh",
            "--execution",
            l14.join("execution.json").to_str().unwrap(),
            "--service",
            l14.join("service-summary.json").to_str().unwrap(),
            "--dependencies",
            l14.join("dependencies.json").to_str().unwrap(),
            "--criteria",
            l14.join("criteria.json").to_str().unwrap(),
            "--out",
            diag_zh.to_str().unwrap(),
        ]),
        0
    );
    let diag_md = fs::read_to_string(diag_zh.join("diagnosis.md")).unwrap();
    assert!(diag_md.contains("性能诊断"));

    let rep_zh = tmp.path().join("rep-zh");
    assert_eq!(
        run_from_args([
            "lc",
            "report",
            "--lang",
            "zh",
            "--diagnosis",
            diag_zh.join("diagnosis.json").to_str().unwrap(),
            "--out",
            rep_zh.to_str().unwrap(),
        ]),
        0
    );
    let rep_zh_html = fs::read_to_string(rep_zh.join("report.html")).unwrap();
    assert_safe_html(&rep_zh_html);
    assert!(rep_zh_html.contains(r#"<html lang="zh-CN">"#));
    assert!(rep_zh_html.contains("已验证容量下界"));
    assert!(rep_zh_html.contains("L1 性能诊断"));
    assert!(!rep_zh_html.contains("L1.4"));
    assert!(!rep_zh_html.contains("L1.5"));
}

#[test]
fn l1_keepalive_connection_pool_reuses_connections_and_no_keepalive_flag_disables_it() {
    let accepts = Arc::new(AtomicUsize::new(0));
    let reqs = Arc::new(AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);
    let reqs_srv = Arc::clone(&reqs);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let addr: SocketAddr = rt.block_on(async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                accepts_srv.fetch_add(1, Ordering::SeqCst);
                let rc = Arc::clone(&reqs_srv);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |_req: Request<hyper::body::Incoming>| {
                        rc.fetch_add(1, Ordering::SeqCst);
                        async move {
                            Ok::<_, hyper::Error>(
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-type", "application/json")
                                    .body(Full::new(Bytes::from_static(br#"{"ok":true}"#)))
                                    .unwrap(),
                            )
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });
        addr
    });

    let tmp = TempDir::new("keepalive");
    let spec_path = tmp.path().join("spec.json");
    write_json_file(
        &spec_path,
        &json!({
            "schema": 1,
            "target": {"service": "svc", "environment": "local-test", "revision": "r1"},
            "load": {
                "iterations_per_second": 20,
                "duration_seconds": 1,
                "max_total_requests": 100,
                "max_concurrency": 2,
                "retries": 0,
                "redirects": 0
            },
            "scenarios": [{
                "name": "ping",
                "steps": [{
                    "name": "health",
                    "method": "GET",
                    "path": "/api/ping",
                    "effect": "read",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "json_value", "path": "$.ok", "equals": true}
                    ]
                }]
            }]
        }),
    );

    let plan_out = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            plan_out.to_str().unwrap(),
        ]),
        0
    );

    let base_url = format!("http://{addr}");

    // 1. Default run (Keep-Alive enabled): 20 requests over max_concurrency=2 must reuse connections
    let run_ka = tmp.path().join("run-ka");
    assert_eq!(
        run_from_args([
            "lc",
            "run",
            "--plan",
            plan_out.join("plan.json").to_str().unwrap(),
            "--scenario",
            "ping",
            "--base-url",
            &base_url,
            "--out",
            run_ka.to_str().unwrap(),
        ]),
        0
    );
    let exec_ka = read_json_file(&run_ka.join("execution.json"));
    assert_eq!(exec_ka["keep_alive"], true);
    let ka_reqs = reqs.load(Ordering::SeqCst);
    let ka_accepts = accepts.load(Ordering::SeqCst);
    assert_eq!(ka_reqs, 20);
    assert!(
        ka_accepts <= 4 && ka_accepts < ka_reqs,
        "expected Keep-Alive connection reuse, got {ka_accepts} accepts for {ka_reqs} requests"
    );

    // 2. --no-keepalive run: every request opens a fresh TCP connection
    accepts.store(0, Ordering::SeqCst);
    reqs.store(0, Ordering::SeqCst);
    let run_noka = tmp.path().join("run-noka");
    assert_eq!(
        run_from_args([
            "lc",
            "run",
            "--plan",
            plan_out.join("plan.json").to_str().unwrap(),
            "--scenario",
            "ping",
            "--base-url",
            &base_url,
            "--no-keepalive",
            "--out",
            run_noka.to_str().unwrap(),
        ]),
        0
    );
    let exec_noka = read_json_file(&run_noka.join("execution.json"));
    assert_eq!(exec_noka["keep_alive"], false);
    let noka_reqs = reqs.load(Ordering::SeqCst);
    let noka_accepts = accepts.load(Ordering::SeqCst);
    assert_eq!(noka_reqs, 20);
    assert_eq!(
        noka_accepts, noka_reqs,
        "expected 1 TCP accept per request with --no-keepalive, got {noka_accepts} vs {noka_reqs}"
    );
}

#[test]
fn diagnosis_ingress_queueing_uses_ttfb_p50_and_avoids_mixed_endpoint_false_positive_and_report_contradiction(
) {
    let tmp = TempDir::new("ingress-diag");
    let l14 = repo_root().join("examples/l1.4-synthetic");
    let base_exec = read_json_file(&l14.join("execution.json"));
    let base_metrics = read_json_file(&l14.join("metrics.json"));
    let base_svc = read_json_file(&l14.join("service-summary.json"));

    let make_case = |dir: &Path,
                     ttfb_p50: f64,
                     ttfb_p95: f64,
                     srv_avg: f64,
                     by_step: Value,
                     max_p95_slo: f64| {
        fs::create_dir_all(dir).unwrap();
        let mut ex = base_exec.clone();
        ex["summary"]["latency_ms"]["p50"] = json!(ttfb_p50 + 2.0);
        ex["summary"]["latency_ms"]["p95"] = json!(ttfb_p95 + 5.0);
        ex["summary"]["latency_ms"]["p99"] = json!(ttfb_p95 + 10.0);
        ex["summary"]["latency_ms"]["max"] = json!(ttfb_p95 + 15.0);
        ex["summary"]["timing_breakdown_ms"] = json!({
            "blocked": {"observed": 50, "p50": 0.0, "p95": 0.0, "p99": 0.0, "max": 0.0},
            "connecting": {"observed": 50, "p50": 0.0, "p95": 0.0, "p99": 0.0, "max": 0.0},
            "tls_handshaking": {"observed": 50, "p50": 0.0, "p95": 0.0, "p99": 0.0, "max": 0.0},
            "sending": {"observed": 50, "p50": 0.0, "p95": 0.0, "p99": 0.0, "max": 0.0},
            "waiting": {"observed": 50, "p50": ttfb_p50, "p95": ttfb_p95, "p99": ttfb_p95 + 5.0, "max": ttfb_p95 + 10.0},
            "receiving": {"observed": 50, "p50": 0.2, "p95": 0.4, "p99": 0.5, "max": 0.6},
        });
        ex["summary"]["by_step"] = by_step;

        let mut svc = base_svc.clone();
        let n_pts = svc["service"]["cpu"]["values"].as_array().unwrap().len();
        svc["diagnostics"] = json!({
            "cpu_throttling_ratio": vec![0.0; n_pts],
            "network_drops_per_second": vec![0.0; n_pts],
            "restarts_total": vec![0.0; n_pts],
            "host_node_cpu_ratio": vec![0.25; n_pts],
            "host_node_count": 2,
            "limits_source": "prometheus-historical",
            "capability_coverage": {
                "ingress": false,
                "jvm_runtime": true,
                "http_app_metrics": true,
                "database_exporter": true,
                "cache_exporter": false
            },
            "app_runtime": {
                "hikaricp_pending": vec![0.0; n_pts],
                "hikaricp_active_ratio": vec![0.05; n_pts],
                "jvm_gc_pause_ratio": vec![0.0001; n_pts],
                "jvm_threads_blocked": vec![0.0; n_pts],
                "jvm_threads_waiting": vec![95.0; n_pts],
                "server_http_avg_ms": vec![srv_avg; n_pts]
            }
        });

        write_json_file(&dir.join("execution.json"), &ex);
        write_json_file(&dir.join("metrics.json"), &base_metrics);
        write_json_file(&dir.join("service-summary.json"), &svc);
        write_json_file(
            &dir.join("criteria.json"),
            &json!({"schema": 1, "max_p95_latency_ms": max_p95_slo}),
        );
    };

    // Case 1: Mixed endpoints (fast 32ms + slow 222ms/706ms), overall TTFB P50=185ms / P95=446ms, server avg=82ms
    // Must NOT falsely claim INGRESS_OR_GATEWAY_QUEUEING.
    let c1 = tmp.path().join("case-mixed");
    make_case(
        &c1,
        185.0,
        446.0,
        82.0,
        json!([
            {
                "name": "fast-op", "requests": 15, "request_share": 0.3,
                "http_failed": 0, "http_error_rate": 0.0,
                "business_ok_requests": 15, "business_failed_requests": 0, "business_request_success_rate": 1.0,
                "latency_ms": {"observed": 15, "p50": 32.0, "p95": 90.0, "p99": 100.0, "max": 110.0},
                "ttfb_ms": {"observed": 15, "p50": 31.2, "p95": 89.0, "p99": 99.0, "max": 109.0}
            },
            {
                "name": "slow-env", "requests": 35, "request_share": 0.7,
                "http_failed": 0, "http_error_rate": 0.0,
                "business_ok_requests": 35, "business_failed_requests": 0, "business_request_success_rate": 1.0,
                "latency_ms": {"observed": 35, "p50": 222.0, "p95": 706.0, "p99": 1000.0, "max": 1200.0},
                "ttfb_ms": {"observed": 35, "p50": 221.0, "p95": 705.0, "p99": 995.0, "max": 1195.0}
            }
        ]),
        1000.0,
    );
    let diag1 = diagnose_run(
        &c1.join("execution.json"),
        Some(&c1.join("service-summary.json")),
        None,
        Some(&c1.join("criteria.json")),
    )
    .unwrap();
    assert_eq!(diag1["facts"]["timing_shares"]["ingress_queued"], false);
    assert!(
        !diag1["hypotheses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["code"] == "INGRESS_OR_GATEWAY_QUEUEING"),
        "mixed-endpoint run should not falsely trigger INGRESS_OR_GATEWAY_QUEUEING"
    );
    let html1 = render_diagnosis(&diag1, None);
    assert_safe_html(&html1);
    assert!(!html1.contains("Focus external downstream I/O"));

    // Case 2: True global Ingress queueing (TTFB P50=600ms, server avg=30ms, single endpoint)
    // Must raise INGRESS_OR_GATEWAY_QUEUEING (medium conf since ingress metrics missing)
    // and Layer 6 subchecks must stay consistent (no contradicting red external downstream I/O alert).
    let c2 = tmp.path().join("case-ingress");
    make_case(&c2, 600.0, 820.0, 30.0, json!([]), 500.0);
    let diag2 = diagnose_run(
        &c2.join("execution.json"),
        Some(&c2.join("service-summary.json")),
        None,
        Some(&c2.join("criteria.json")),
    )
    .unwrap();
    assert_eq!(diag2["facts"]["timing_shares"]["ingress_queued"], true);
    let ing = diag2["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["code"] == "INGRESS_OR_GATEWAY_QUEUEING")
        .expect("true global queueing should raise INGRESS_OR_GATEWAY_QUEUEING");
    assert_eq!(ing["confidence"], "medium");
    let html2 = render_diagnosis(&diag2, None);
    assert_safe_html(&html2);
    assert!(html2.contains("Ingress / gateway queueing"));
    assert!(!html2.contains("Focus external downstream I/O"));
}

#[test]
fn w3c_traceparent_injection_tempo_jaeger_zipkin_parsing_and_diagnose_report_e2e() {
    use loadcompass::tracing::parse_trace_payload;

    // 1. Unit-verify Jaeger and Zipkin v2 payload parsing & URL query-string sanitization
    let jaeger_payload = json!({
        "data": [{
            "traceID": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "processes": {"p1": {"serviceName": "orders-api"}},
            "spans": [
                {
                    "spanID": "1111111111111111",
                    "operationName": "GET /api/orders",
                    "duration": 220000,
                    "processID": "p1",
                    "tags": [{"key": "span.kind", "value": "server"}]
                },
                {
                    "spanID": "2222222222222222",
                    "operationName": "OrderMapper.findItems",
                    "duration": 90000,
                    "processID": "p1",
                    "references": [{"refType": "CHILD_OF", "spanID": "1111111111111111"}],
                    "tags": [
                        {"key": "db.system", "value": "mysql"},
                        {"key": "db.statement.id", "value": "OrderMapper.findItems"}
                    ]
                }
            ]
        }]
    });
    let (jb, jspans) =
        parse_trace_payload(&jaeger_payload, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap();
    assert_eq!(jb, "jaeger");
    assert_eq!(jspans.len(), 2);
    assert_eq!(jspans[1].kind, "db");
    assert_eq!(jspans[1].operation, "OrderMapper.findItems");
    assert!((jspans[1].duration_ms - 90.0).abs() < 0.01);

    let zipkin_payload = json!([
        {
            "traceId": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "id": "1111",
            "name": "http get",
            "kind": "SERVER",
            "duration": 150000,
            "localEndpoint": {"serviceName": "gateway"}
        },
        {
            "traceId": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "id": "2222",
            "parentId": "1111",
            "name": "http get",
            "kind": "CLIENT",
            "duration": 120000,
            "localEndpoint": {"serviceName": "gateway"},
            "tags": {
                "http.method": "GET",
                "http.url": "https://downstream.internal/api/v1/users?token=secret123",
                "peer.service": "user-svc"
            }
        }
    ]);
    let (zb, zspans) =
        parse_trace_payload(&zipkin_payload, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
    assert_eq!(zb, "zipkin");
    assert_eq!(zspans.len(), 2);
    assert_eq!(zspans[1].kind, "http_client");
    assert!(!zspans[1].operation.contains("secret123"));
    assert!(zspans[1].operation.contains("/api/v1/users"));

    // 2. Real loopback target service + mock Grafana Tempo OTLP JSON server
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let seen_traceparents: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let tp_clone = Arc::clone(&seen_traceparents);

    let (target_addr, target_handle) = rt.block_on(spawn_server(move |req| {
        let seen = Arc::clone(&tp_clone);
        async move {
            if let Some(tp) = req
                .headers()
                .get("traceparent")
                .and_then(|v| v.to_str().ok())
            {
                seen.lock().unwrap().push(tp.to_string());
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
            json_resp(StatusCode::OK, json!({"ok": true}))
        }
    }));

    let (tempo_addr, tempo_handle) = rt.block_on(spawn_server(move |req| async move {
        let path = req.uri().path().to_string();
        if let Some(tid) = path.strip_prefix("/api/traces/") {
            // Return Tempo OTLP JSON with 1 root server span, 1 slow downstream RPC (180ms),
            // and 4 N+1 MyBatis DB calls (20ms each = 80ms total)
            let base_ns: u64 = 1_700_000_000_000_000_000;
            let mut spans = vec![
                json!({
                    "traceId": tid,
                    "spanId": "aaaa000000000001",
                    "name": "GET /api/envs",
                    "kind": "SPAN_KIND_SERVER",
                    "startTimeUnixNano": base_ns.to_string(),
                    "endTimeUnixNano": (base_ns + 280_000_000).to_string(),
                    "attributes": [
                        {"key": "http.request.method", "value": {"stringValue": "GET"}},
                        {"key": "http.url", "value": {"stringValue": "https://example.test/api/envs"}}
                    ]
                }),
                json!({
                    "traceId": tid,
                    "spanId": "aaaa000000000099",
                    "parentSpanId": "aaaa000000000001",
                    "name": "secured request",
                    "kind": "SPAN_KIND_INTERNAL",
                    "startTimeUnixNano": (base_ns + 2_000_000).to_string(),
                    "endTimeUnixNano": (base_ns + 275_000_000).to_string(),
                    "attributes": []
                }),
                json!({
                    "traceId": tid,
                    "spanId": "aaaa000000000002",
                    "parentSpanId": "aaaa000000000099",
                    "name": "GET /downstream/quota",
                    "kind": "SPAN_KIND_CLIENT",
                    "startTimeUnixNano": (base_ns + 5_000_000).to_string(),
                    "endTimeUnixNano": (base_ns + 185_000_000).to_string(),
                    "attributes": [
                        {"key": "http.request.method", "value": {"stringValue": "GET"}},
                        {"key": "url.full", "value": {"stringValue": "http://quota-svc/api/check?token=should-strip"}},
                        {"key": "peer.service", "value": {"stringValue": "quota-svc"}}
                    ]
                }),
            ];
            for i in 0..4_u64 {
                spans.push(json!({
                    "traceId": tid,
                    "spanId": format!("bbbb00000000000{}", i + 1),
                    "parentSpanId": "aaaa000000000001",
                    "name": "EnvMapper.selectById",
                    "kind": "SPAN_KIND_CLIENT",
                    "startTimeUnixNano": (base_ns + 190_000_000 + i * 20_000_000).to_string(),
                    "endTimeUnixNano": (base_ns + 210_000_000 + i * 20_000_000).to_string(),
                    "attributes": [
                        {"key": "db.system", "value": {"stringValue": "mysql"}},
                        {"key": "db.statement.id", "value": {"stringValue": "EnvMapper.selectById"}}
                    ]
                }));
            }
            return json_resp(
                StatusCode::OK,
                json!({
                    "batches": [{
                        "resource": {
                            "attributes": [{"key": "service.name", "value": {"stringValue": "demo-svc"}}]
                        },
                        "scopeSpans": [{ "spans": spans }]
                    }]
                }),
            );
        }
        json_resp(StatusCode::NOT_FOUND, json!({"error": "not found"}))
    }));

    let tmp = TempDir::new("trace-e2e");
    let spec_path = tmp.path().join("spec.json");
    write_json_file(
        &spec_path,
        &json!({
            "schema": 1,
            "target": {"service": "demo-svc", "environment": "test", "revision": "r1"},
            "load": {
                "iterations_per_second": 5,
                "duration_seconds": 2,
                "max_total_requests": 20,
                "max_concurrency": 5,
                "retries": 0,
                "redirects": 0
            },
            "scenarios": [{
                "name": "env-list",
                "steps": [{
                    "name": "list-envs",
                    "method": "GET",
                    "path": "/api/envs",
                    "effect": "read",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "json_value", "path": "$.ok", "equals": true}
                    ]
                }]
            }]
        }),
    );
    let plan_dir = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap(),
        ]),
        0
    );

    // 2a. Default `lc run` injects W3C traceparent and records slow_traces
    let run_dir = tmp.path().join("run-traced");
    let base_url = format!("http://{target_addr}");
    assert_eq!(
        run_from_args([
            "lc",
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "env-list",
            "--base-url",
            &base_url,
            "--out",
            run_dir.to_str().unwrap(),
        ]),
        0
    );
    let exec_doc = read_json_file(&run_dir.join("execution.json"));
    assert_eq!(exec_doc["trace_w3c"], true);
    let slow_traces = exec_doc["summary"]["slow_traces"].as_array().unwrap();
    assert!(!slow_traces.is_empty());
    {
        let tps = seen_traceparents.lock().unwrap();
        assert_eq!(tps.len(), 10);
        for tp in tps.iter() {
            let parts: Vec<&str> = tp.split('-').collect();
            assert_eq!(parts.len(), 4);
            assert_eq!(parts[0], "00");
            assert_eq!(parts[1].len(), 32);
            assert_eq!(parts[2].len(), 16);
            assert_eq!(parts[3], "01");
        }
    }

    // 2b. `--no-trace-w3c` disables traceparent injection
    seen_traceparents.lock().unwrap().clear();
    let run_notrace = tmp.path().join("run-notrace");
    assert_eq!(
        run_from_args([
            "lc",
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "env-list",
            "--base-url",
            &base_url,
            "--no-trace-w3c",
            "--out",
            run_notrace.to_str().unwrap(),
        ]),
        0
    );
    let exec_nt = read_json_file(&run_notrace.join("execution.json"));
    assert_eq!(exec_nt["trace_w3c"], false);
    assert!(seen_traceparents.lock().unwrap().is_empty());

    // 3. `lc traces --backend-url` queries mock Tempo & aggregates spans + N+1 detection
    let traces_dir = tmp.path().join("traces");
    let tempo_url = format!("http://{tempo_addr}");
    assert_eq!(
        run_from_args([
            "lc",
            "traces",
            "--execution",
            run_dir.join("execution.json").to_str().unwrap(),
            "--backend-url",
            &tempo_url,
            "--limit",
            "5",
            "--out",
            traces_dir.to_str().unwrap(),
        ]),
        0
    );
    target_handle.abort();
    tempo_handle.abort();

    let traces_doc = read_json_file(&traces_dir.join("traces.json"));
    assert_eq!(traces_doc["backend"], "tempo");
    assert_eq!(traces_doc["found_traces"], 5);
    assert_eq!(traces_doc["queried_traces"], 5);
    let top_spans = traces_doc["top_spans"].as_array().unwrap();
    assert!(top_spans.len() >= 2);
    assert_eq!(top_spans[0]["kind"], "http_client");
    assert_eq!(top_spans[0]["operation"], "GET /api/check");
    assert_eq!(top_spans[0]["peer"], "quota-svc");
    assert!(!top_spans[0]["operation"]
        .as_str()
        .unwrap()
        .contains("should-strip"));
    let n1 = traces_doc["n_plus_one_suspects"].as_array().unwrap();
    assert_eq!(n1.len(), 1);
    assert_eq!(n1[0]["operation"], "EnvMapper.selectById");
    assert_eq!(n1[0]["avg_calls_per_trace"], 4.0);

    // 4. `lc diagnose --traces` raises TRACE_SPAN_BOTTLENECK & `lc report` renders EN + ZH HTML
    let diag_dir = tmp.path().join("diag-traced");
    let diag_code = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        run_dir.join("execution.json").to_str().unwrap(),
        "--traces",
        traces_dir.join("traces.json").to_str().unwrap(),
        "--out",
        diag_dir.to_str().unwrap(),
    ]);
    assert!(matches!(diag_code, 0 | 3));
    let diag_doc = read_json_file(&diag_dir.join("diagnosis.json"));
    assert_eq!(diag_doc["facts"]["trace_breakdown"]["available"], true);
    assert!(diag_doc["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["code"] == "TRACE_SPAN_BOTTLENECK"));

    let rep_en = tmp.path().join("rep-en");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "report",
            "--diagnosis",
            diag_dir.join("diagnosis.json").to_str().unwrap(),
            "--out",
            rep_en.to_str().unwrap(),
        ]),
        0
    );
    let html_en = fs::read_to_string(rep_en.join("report.html")).unwrap();
    assert_safe_html(&html_en);
    assert!(html_en.contains("max-width:1440px"));
    assert!(html_en.contains("Distributed Trace Internal Span Breakdown"));
    assert!(html_en.contains("<code>GET /api/check</code>"));
    assert!(html_en.contains("quota-svc"));
    assert!(!html_en.contains("`GET /api/check`"));
    assert!(html_en.contains("EnvMapper.selectById"));
    assert!(html_en.contains("N+1 Suspect"));

    let rep_zh = tmp.path().join("rep-zh");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "zh",
            "report",
            "--diagnosis",
            diag_dir.join("diagnosis.json").to_str().unwrap(),
            "--out",
            rep_zh.to_str().unwrap(),
        ]),
        0
    );
    let html_zh = fs::read_to_string(rep_zh.join("report.html")).unwrap();
    assert_safe_html(&html_zh);
    assert!(html_zh.contains("分布式链路内部 Span 拆解"));
    assert!(html_zh.contains("疑似 N+1"));

    // 4b. Multi-endpoint `by_step` renders per-endpoint `.step-trace-card` sections (EN + ZH)
    let mut multi_diag = diag_doc.clone();
    multi_diag["facts"]["trace_breakdown"]["by_step"] = json!({
        "list-envs": [
            {
                "operation": "POST /downstream/env-pipelines",
                "kind": "http_client",
                "peer": "ci-svc",
                "trace_count": 10,
                "avg_calls_per_trace": 1.0,
                "p50_ms": 1850.0,
                "p95_ms": 1920.0,
                "total_ms_per_trace_avg": 1909.6,
                "share_of_trace_avg": 0.97,
                "n_plus_one_suspect": false
            }
        ],
        "env-detail": [
            {
                "operation": "POST /downstream/env-pipelines",
                "kind": "http_client",
                "peer": "ci-svc",
                "trace_count": 2,
                "avg_calls_per_trace": 1.0,
                "p50_ms": 1950.0,
                "p95_ms": 1960.0,
                "total_ms_per_trace_avg": 1956.6,
                "share_of_trace_avg": 0.977,
                "n_plus_one_suspect": false
            },
            {
                "operation": "EnvMapper.selectDetail",
                "kind": "db",
                "trace_count": 2,
                "avg_calls_per_trace": 1.0,
                "p50_ms": 6.2,
                "p95_ms": 7.1,
                "total_ms_per_trace_avg": 6.5,
                "share_of_trace_avg": 0.003,
                "n_plus_one_suspect": false
            }
        ]
    });
    let html_multi_en =
        loadcompass::report::render_diagnosis_lang(&multi_diag, None, loadcompass::i18n::Lang::En);
    assert_safe_html(&html_multi_en);
    assert_eq!(
        html_multi_en.matches(r#"class="step-trace-card""#).count(),
        2
    );
    assert!(html_multi_en.contains("Endpoint <code>env-detail</code>"));
    assert!(html_multi_en.contains("Endpoint <code>list-envs</code>"));
    assert!(
        html_multi_en
            .find("Endpoint <code>env-detail</code>")
            .unwrap()
            < html_multi_en
                .find("Endpoint <code>list-envs</code>")
                .unwrap()
    );
    assert!(!html_multi_en
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));

    let html_multi_zh =
        loadcompass::report::render_diagnosis_lang(&multi_diag, None, loadcompass::i18n::Lang::Zh);
    assert_safe_html(&html_multi_zh);
    assert_eq!(
        html_multi_zh.matches(r#"class="step-trace-card""#).count(),
        2
    );
    assert!(html_multi_zh.contains("接口 <code>env-detail</code>"));
    assert!(html_multi_zh.contains("接口 <code>list-envs</code>"));

    // 5. `lc diagnose` without `--traces` still exposes captured slow_traces + hint in HTML
    let diag_no_tr = tmp.path().join("diag-no-traces");
    let _ = run_from_args([
        "lc",
        "diagnose",
        "--execution",
        run_dir.join("execution.json").to_str().unwrap(),
        "--out",
        diag_no_tr.to_str().unwrap(),
    ]);
    let diag_nt_doc = read_json_file(&diag_no_tr.join("diagnosis.json"));
    assert_eq!(diag_nt_doc["facts"]["trace_breakdown"]["available"], false);
    assert!(!diag_nt_doc["facts"]["trace_breakdown"]["slow_traces"]
        .as_array()
        .unwrap()
        .is_empty());
    let html_nt = render_diagnosis(&diag_nt_doc, None);
    assert_safe_html(&html_nt);
    assert!(html_nt.contains("lc traces --execution execution.json"));
}

#[test]
fn tuning_levers_and_runtime_params_compare_diff_e2e() {
    let tmp = TempDir::new("tuning-levers");

    // Build a synthetic L2 execution + service pair with async backlog & healthy resource headroom.
    let start_ts = 1_700_000_100i64;
    let end_ts = start_ts + 30;
    let mut buckets = Vec::new();
    for i in 0..30 {
        let ts = start_ts + i;
        buckets.push(json!({
            "ts": ts,
            "iterations": 2,
            "dropped_iterations": 0,
            "requests": 2,
            "http_failed": 0,
            "business_ok_requests": 2,
            "business_failed_requests": 0,
            "business_ok_iterations": 2,
            "business_failed_iterations": 0,
            "peak_vus": 6,
            "latency_ms": {"observed": 2, "p50": 80.0, "p95": 160.0, "p99": 160.0, "max": 160.0}
        }));
    }
    let metrics_doc = json!({
        "schema": 1,
        "run": "11111111222222223333333344444455",
        "bucket_seconds": 1,
        "started_unix": start_ts,
        "ended_unix": end_ts,
        "units": {"latency_ms": "ms", "cpu_ratio": "ratio_0_1", "memory_ratio": "ratio_0_1"},
        "buckets": buckets,
        "generator_headroom": {
            "source": "synthetic",
            "samples": [{"ts": start_ts + 10, "cpu_ratio": 0.2, "memory_ratio": 0.3}]
        }
    });
    let base_dir = tmp.path().join("exec-base");
    fs::create_dir_all(&base_dir).unwrap();
    fs::write(
        base_dir.join("metrics.json"),
        serde_json::to_string_pretty(&metrics_doc).unwrap(),
    )
    .unwrap();
    let exec_doc = json!({
        "schema": 1,
        "level": "L2",
        "run": "11111111222222223333333344444455",
        "target": {"service": "order-async", "environment": "staging", "revision": "rev-1"},
        "scenario": "create-order",
        "base_url": "http://127.0.0.1:8787",
        "status": "passed",
        "reason": "process_exit",
        "exit_code": 0,
        "load": {
            "iterations_per_second": 3,
            "requests_per_iteration": 1,
            "duration_seconds": 30,
            "iterations": 90,
            "request_count": 90,
            "max_total_requests": 100,
            "max_concurrency": 20,
            "retries": 0,
            "redirects": 0
        },
        "steps": [
            {"name": "create-order", "method": "POST", "path": "/api/orders", "effect": "write", "assertions": [{"kind": "status", "equals": 202}]}
        ],
        "window": {
            "started_at": "2025-01-01T00:00:00+00:00",
            "ended_at": "2025-01-01T00:00:30+00:00",
            "started_unix": start_ts,
            "ended_unix": end_ts,
            "actual_duration_seconds": 30.0
        },
        "metrics_file": "metrics.json",
        "summary": {
            "planned_iterations": 90,
            "completed_iterations": 60,
            "dropped_iterations": 0,
            "planned_requests": 90,
            "actual_requests": 60,
            "http_failed_requests": 0,
            "business_ok_requests": 60,
            "business_failed_requests": 0,
            "business_ok_iterations": 54,
            "business_failed_iterations": 6,
            "peak_vus": 6,
            "latency_ms": {"observed": 60, "p50": 80.0, "p95": 160.0, "p99": 180.0, "max": 195.0},
            "l2_metrics": {
                "submit_ok": 60,
                "submit_failed": 0,
                "submit_success_rate": 1.0,
                "terminal_ok": 54,
                "terminal_failed": 6,
                "terminal_success_rate": 0.90,
                "submit_latency_ms": {"observed": 60, "p50": 80.0, "p95": 160.0, "p99": 180.0, "max": 195.0},
                "completion_latency_ms": {"observed": 60, "p50": 6000.0, "p95": 30000.0, "p99": 30500.0, "max": 31000.0}
            }
        },
        "l2_lifecycle": {
            "misrouting_probe": {"attempted": true, "passed": true, "status": 403, "expected_statuses": [400, 403]},
            "drain": {"drained_cleanly": true, "drain_timeout_seconds": 45},
            "cleanup": {"attempted": true, "passed": true, "status": 200, "duration_seconds": 0.2},
            "residue_check": {"attempted": true, "passed": true, "status": 200, "remaining": 0},
            "isolation_dependencies": {
                "credentials": "isolated",
                "database": "isolated",
                "cache": "isolated",
                "queue": "isolated",
                "scheduler": "blocked",
                "external_calls": "mock"
            }
        }
    });
    fs::write(
        base_dir.join("execution.json"),
        serde_json::to_string_pretty(&exec_doc).unwrap(),
    )
    .unwrap();

    // Service summary with ample CPU (33%) & DB pool (45%, 0 pending) headroom
    let mut cpu_vals = Vec::new();
    let mut mem_vals = Vec::new();
    let mut hikari_act = Vec::new();
    let mut hikari_pend = Vec::new();
    for step in 0..8 {
        let ts = start_ts - 10 + step * 10;
        let in_load = ts >= start_ts && ts <= end_ts;
        cpu_vals.push(if in_load { 0.66 } else { 0.10 });
        mem_vals.push(420.0);
        hikari_act.push(if in_load { 0.45 } else { 0.05 });
        hikari_pend.push(0.0);
    }
    let svc_headroom = json!({
        "schema": 1,
        "level": "L0",
        "run": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "source": "synthetic",
        "target": {"service": "order-async", "environment": "staging", "revision": "rev-1"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 2.0, "memory": 1024.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": cpu_vals},
            "memory": {"values": mem_vals}
        },
        "diagnostics": {
            "app_runtime": {
                "hikaricp_active_ratio": hikari_act,
                "hikaricp_pending": hikari_pend
            }
        },
        "gaps": []
    });
    let svc_headroom_path = tmp.path().join("svc-headroom.json");
    fs::write(
        &svc_headroom_path,
        serde_json::to_string_pretty(&svc_headroom).unwrap(),
    )
    .unwrap();

    // 1. Reject sensitive runtime parameter keys
    assert_eq!(
        run_from_args([
            "lc",
            "diagnose",
            "--execution",
            base_dir.join("execution.json").to_str().unwrap(),
            "--param",
            "db_password=secret",
            "--out",
            tmp.path().join("diag-secret-reject").to_str().unwrap(),
        ]),
        2
    );

    // 2. Diagnose baseline with custom `--param` values
    let diag_base_dir = tmp.path().join("diag-base");
    let code = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_headroom_path.to_str().unwrap(),
        "--param",
        "worker_capacity=8",
        "--param",
        "poll_interval=PT1S",
        "--out",
        diag_base_dir.to_str().unwrap(),
    ]);
    assert_eq!(code, 3);
    let diag_base = read_json_file(&diag_base_dir.join("diagnosis.json"));
    assert_eq!(diag_base["facts"]["runtime_params"]["worker_capacity"], "8");
    assert_eq!(
        diag_base["facts"]["runtime_params"]["poll_interval"],
        "PT1S"
    );
    let wc = &diag_base["facts"]["write_lifecycle"]["worker_concurrency"];
    assert_eq!(wc["status"], "underprovisioned");
    assert!(wc["recommended_per_replica"].as_i64().unwrap() >= 12);
    assert!(diag_base["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["code"] == "ASYNC_WORKER_CONCURRENCY_UNDERPROVISIONED"));
    assert!(diag_base["retest_plan"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["action"] == "tune_async_worker_concurrency"));
    let tunings = diag_base["tuning_recommendations"].as_array().unwrap();
    assert!(tunings
        .iter()
        .any(|t| t["category"] == "concurrency_sizing" && t["direction"] == "increase"));

    let html_en =
        loadcompass::report::render_diagnosis_lang(&diag_base, None, loadcompass::i18n::Lang::En);
    assert_safe_html(&html_en);
    assert!(html_en.contains("Experiment Parameter Snapshot"));
    assert!(html_en.contains("worker_capacity"));
    assert!(html_en.contains("Parameter &amp; Mechanism Tuning Levers"));
    assert!(html_en.contains("Concurrency / Worker Pool"));
    assert!(!html_en
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));

    let html_zh =
        loadcompass::report::render_diagnosis_lang(&diag_base, None, loadcompass::i18n::Lang::Zh);
    assert_safe_html(&html_zh);
    assert!(html_zh.contains("本次压测关键参数快照"));
    assert!(html_zh.contains("机制与参数调优建议"));
    assert!(html_zh.contains("并发度 / 消费槽位"));

    // 3. Constrained DB pool switches concurrency_sizing to `hold` and adds `connection_pool` lever
    let mut svc_constrained = svc_headroom.clone();
    svc_constrained["diagnostics"]["app_runtime"]["hikaricp_active_ratio"] =
        json!([0.1, 0.95, 0.98, 0.95, 0.96, 0.2, 0.1, 0.1]);
    svc_constrained["diagnostics"]["app_runtime"]["hikaricp_pending"] =
        json!([0.0, 4.0, 6.0, 4.0, 3.0, 0.0, 0.0, 0.0]);
    let svc_con_path = tmp.path().join("svc-constrained.json");
    fs::write(
        &svc_con_path,
        serde_json::to_string_pretty(&svc_constrained).unwrap(),
    )
    .unwrap();
    let diag_con_dir = tmp.path().join("diag-constrained");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_con_path.to_str().unwrap(),
        "--out",
        diag_con_dir.to_str().unwrap(),
    ]);
    let diag_con = read_json_file(&diag_con_dir.join("diagnosis.json"));
    assert_eq!(
        diag_con["facts"]["write_lifecycle"]["worker_concurrency"]["status"],
        "resource_constrained"
    );
    let con_tunings = diag_con["tuning_recommendations"].as_array().unwrap();
    assert!(con_tunings
        .iter()
        .any(|t| t["category"] == "concurrency_sizing" && t["direction"] == "hold"));
    assert!(con_tunings
        .iter()
        .any(|t| t["category"] == "connection_pool" && t["direction"] == "optimize"));

    // 4. Candidate run with updated `--param` values produces `parameter_changes` in `lc compare`
    let diag_cand_dir = tmp.path().join("diag-cand");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_headroom_path.to_str().unwrap(),
        "--param",
        "worker_capacity=12",
        "--param",
        "poll_interval=PT1S",
        "--param",
        "batch_size=50",
        "--out",
        diag_cand_dir.to_str().unwrap(),
    ]);
    let cmp_dir = tmp.path().join("cmp-params");
    let _ = run_from_args([
        "lc",
        "--lang",
        "zh",
        "compare",
        "--baseline",
        diag_base_dir.join("diagnosis.json").to_str().unwrap(),
        "--candidate",
        diag_cand_dir.join("diagnosis.json").to_str().unwrap(),
        "--allow-unverified-scale",
        "--out",
        cmp_dir.to_str().unwrap(),
    ]);
    let cmp_doc = read_json_file(&cmp_dir.join("comparison.json"));
    let pchanges = cmp_doc["parameter_changes"].as_array().unwrap();
    assert_eq!(pchanges.len(), 3);
    assert!(pchanges.iter().any(|p| p["key"] == "worker_capacity"
        && p["baseline"] == "8"
        && p["candidate"] == "12"
        && p["status"] == "changed"));
    assert!(pchanges
        .iter()
        .any(|p| p["key"] == "batch_size" && p["candidate"] == "50" && p["status"] == "added"));
    assert!(pchanges
        .iter()
        .any(|p| p["key"] == "poll_interval" && p["status"] == "unchanged"));

    let cmp_html = fs::read_to_string(cmp_dir.join("report.html")).unwrap();
    assert_safe_html(&cmp_html);
    assert!(cmp_html.contains("调参变更对照"));
    assert!(cmp_html.contains("worker_capacity"));
    assert!(cmp_html.contains("batch_size"));

    // 5. Verify 4-part diagnosis narrative order (EN + ZH) and no waiting-thread external-IO over-claim
    let p1 = html_en.find("Test Overview &amp; Context").unwrap();
    let p2 = html_en.find("Results &amp; Bottleneck Analysis").unwrap();
    let p3 = html_en.find("Optimization &amp; Retest Plan").unwrap();
    let p4 = html_en.find("Trends &amp; Reference Details").unwrap();
    assert!(p1 < p2 && p2 < p3 && p3 < p4);
    assert!(!html_en.contains("Focus external downstream I/O"));
    assert!(!html_zh.contains("聚焦下游外部 I/O"));
    let z1 = html_zh.find("压测基本信息与背景").unwrap();
    let z2 = html_zh.find("压测结果与问题定位").unwrap();
    let z3 = html_zh.find("优化与复测建议").unwrap();
    let z4 = html_zh.find("其它信息与参考附录").unwrap();
    assert!(z1 < z2 && z2 < z3 && z3 < z4);

    // 6. Optional auto-sized max_concurrency & L2 under-provisioned concurrency notice
    let mut l2_auto = read_json_file(&repo_root().join("examples/l2-write-plan.example.json"));
    l2_auto["load"]
        .as_object_mut()
        .unwrap()
        .remove("max_concurrency");
    l2_auto["load"]["iterations_per_second"] = json!(3);
    l2_auto["scenarios"][0]["steps"][0]["poll"]["timeout_ms"] = json!(30000);
    let l2_auto_path = tmp.path().join("l2-auto.json");
    write_json_file(&l2_auto_path, &l2_auto);
    let l2_auto_out = tmp.path().join("l2-auto-plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            l2_auto_path.to_str().unwrap(),
            "--out",
            l2_auto_out.to_str().unwrap(),
        ]),
        0
    );
    let l2_auto_plan = read_json_file(&l2_auto_out.join("plan.json"));
    assert_eq!(l2_auto_plan["load"]["max_concurrency"], 90);
    assert_eq!(l2_auto_plan["load"]["max_concurrency_auto"], true);
    let l2_auto_md = fs::read_to_string(l2_auto_out.join("review.md")).unwrap();
    assert!(l2_auto_md.contains("max_concurrency: 90 (auto-sized)"));

    // Explicit small max_concurrency on L2 async emits non-blocking notice
    let mut l2_small = l2_auto.clone();
    l2_small["load"]["max_concurrency"] = json!(10);
    let l2_small_path = tmp.path().join("l2-small.json");
    write_json_file(&l2_small_path, &l2_small);
    let l2_small_out = tmp.path().join("l2-small-plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            l2_small_path.to_str().unwrap(),
            "--out",
            l2_small_out.to_str().unwrap(),
        ]),
        0
    );
    let l2_small_rev = read_json_file(&l2_small_out.join("plan.json"));
    assert!(l2_small_rev["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f == "MAX_CONCURRENCY_MAY_CAP_ASYNC"));

    // 7. Repeatable --dep-service ingests L0 summary.json of a throttled DB pod and attributes root cause
    let dep_mysql_doc = json!({
        "schema": 1,
        "level": "L0",
        "run": "cccccccccccccccccccccccccccccccc",
        "source": "prometheus-live",
        "target": {"service": "mysql", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 1.0, "memory": 512.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.1, 0.72, 0.78, 0.75, 0.70, 0.1, 0.1, 0.1]},
            "memory": {"values": [280.0, 280.0, 280.0, 280.0, 280.0, 280.0, 280.0, 280.0]}
        },
        "diagnostics": {
            "cpu_throttling_ratio": [0.0, 0.35, 0.72, 0.45, 0.30, 0.0, 0.0, 0.0],
            "restarts_total": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        },
        "gaps": []
    });
    let dep_mysql_path = tmp.path().join("mysql-summary.json");
    write_json_file(&dep_mysql_path, &dep_mysql_doc);
    let diag_dep_dir = tmp.path().join("diag-with-dep");
    let dep_arg = format!("mysql:db={}", dep_mysql_path.to_str().unwrap());
    let _ = run_from_args([
        "lc",
        "--lang",
        "zh",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_con_path.to_str().unwrap(),
        "--dep-service",
        &dep_arg,
        "--out",
        diag_dep_dir.to_str().unwrap(),
    ]);
    let diag_dep = read_json_file(&diag_dep_dir.join("diagnosis.json"));
    assert_eq!(diag_dep["facts"]["dependencies"]["status"], "observed");
    assert_eq!(diag_dep["hypotheses"][0]["code"], "DEPENDENCY_BOTTLENECK");
    let dep_tunings = diag_dep["tuning_recommendations"].as_array().unwrap();
    assert!(dep_tunings
        .iter()
        .any(|t| t["category"] == "connection_pool" && t["direction"] == "hold"));
    assert!(dep_tunings
        .iter()
        .any(|t| t["category"] == "runtime_and_quota"
            && t["summary"].as_str().unwrap_or("").contains("mysql")));
    let dep_html_zh =
        loadcompass::report::render_diagnosis_lang(&diag_dep, None, loadcompass::i18n::Lang::Zh);
    assert_safe_html(&dep_html_zh);
    assert!(dep_html_zh.contains("依赖 <code>mysql</code>（db）受限"));
    assert!(dep_html_zh.contains("72.0%"));

    // 8. L2 async queue starvation / FIFO overtaking surfaces as primary diagnosis & tuning lever
    //    even when DB pool active ratio is 82% with 0 pending.
    let mut exec_starved = read_json_file(&base_dir.join("execution.json"));
    exec_starved["summary"]["l2_metrics"]["terminal_ok"] = json!(84);
    exec_starved["summary"]["l2_metrics"]["terminal_failed"] = json!(57);
    exec_starved["summary"]["l2_metrics"]["terminal_timed_out"] = json!(57);
    exec_starved["summary"]["l2_metrics"]["terminal_success_rate"] = json!(0.5957);
    exec_starved["summary"]["l2_metrics"]["completion_latency_ms"] = json!({
        "observed": 141, "p50": 21205.0, "p95": 30483.0, "p99": 30562.0, "max": 30638.0
    });
    exec_starved["summary"]["l2_metrics"]["async_fairness"] = json!({
        "step": "submit-work",
        "observed": 141,
        "ok_count": 84,
        "timed_out_count": 57,
        "explicit_failed_count": 0,
        "ok_p10_ms": 9100.0,
        "ok_p50_ms": 14500.0,
        "ok_p90_ms": 27200.0,
        "ok_spread_ratio": 2.99,
        "gap_ms": 3625.0,
        "eligible_timed_out": 42,
        "overtaken_timed_out": 39,
        "timed_out_overtaken_ratio": 0.9286,
        "ok_compared_pairs": 1800,
        "ok_overtake_pairs": 540,
        "ok_overtake_ratio": 0.30,
        "early_half_timeout_rate": 0.41,
        "late_half_timeout_rate": 0.39,
        "starvation_suspected": true
    });
    let exec_starved_path = base_dir.join("exec-starved.json");
    write_json_file(&exec_starved_path, &exec_starved);
    let mut svc_mid_pool = svc_headroom.clone();
    svc_mid_pool["diagnostics"]["app_runtime"]["hikaricp_active_ratio"] =
        json!([0.1, 0.82, 0.825, 0.80, 0.78, 0.2, 0.1, 0.1]);
    svc_mid_pool["diagnostics"]["app_runtime"]["hikaricp_pending"] =
        json!([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    let svc_mid_path = tmp.path().join("svc-mid-pool.json");
    write_json_file(&svc_mid_path, &svc_mid_pool);

    let diag_starved_dir = tmp.path().join("diag-starved");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        exec_starved_path.to_str().unwrap(),
        "--service",
        svc_mid_path.to_str().unwrap(),
        "--out",
        diag_starved_dir.to_str().unwrap(),
    ]);
    let diag_starved = read_json_file(&diag_starved_dir.join("diagnosis.json"));
    assert_eq!(
        diag_starved["hypotheses"][0]["code"],
        "ASYNC_QUEUE_STARVATION_OR_UNFAIR_SCHEDULING"
    );
    let st_tunings = diag_starved["tuning_recommendations"].as_array().unwrap();
    assert_eq!(st_tunings[0]["category"], "queue_scheduling");
    assert_eq!(st_tunings[0]["direction"], "optimize");
    assert!(diag_starved["retest_plan"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["action"] == "fix_async_queue_fairness"));
    let st_html_en = loadcompass::report::render_diagnosis_lang(
        &diag_starved,
        None,
        loadcompass::i18n::Lang::En,
    );
    assert_safe_html(&st_html_en);
    assert!(st_html_en.contains("Async Queue Starvation or Unfair Scheduling"));
    assert!(st_html_en.contains("Queue Scheduling &amp; Fairness"));
    assert!(st_html_en.contains("Async queue fairness alert:"));
    assert!(!st_html_en
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));

    let diag_starved_zh_dir = tmp.path().join("diag-starved-zh");
    let _ = run_from_args([
        "lc",
        "--lang",
        "zh",
        "diagnose",
        "--execution",
        exec_starved_path.to_str().unwrap(),
        "--service",
        svc_mid_path.to_str().unwrap(),
        "--out",
        diag_starved_zh_dir.to_str().unwrap(),
    ]);
    let diag_starved_zh = read_json_file(&diag_starved_zh_dir.join("diagnosis.json"));
    let st_html_zh = loadcompass::report::render_diagnosis_lang(
        &diag_starved_zh,
        None,
        loadcompass::i18n::Lang::Zh,
    );
    assert_safe_html(&st_html_zh);
    assert!(st_html_zh.contains("异步队列调度不公平 / 任务饥饿"));
    assert!(st_html_zh.contains("队列调度与公平性"));
    assert!(st_html_zh.contains("异步队列公平性告警："));

    // 9. Saturated sandbox mock Pod via --dep-service NAME:mock=SUMMARY_JSON invalidates measurement
    //    as MOCK_DEPENDENCY_SATURATED rather than blaming the target service or real dependencies.
    let parsed_shorthand =
        loadcompass::diagnosis::parse_dep_service_spec("wiremock:mock=/tmp/wm.json").unwrap();
    assert_eq!(parsed_shorthand.name, "wiremock");
    assert_eq!(parsed_shorthand.kind, "downstream_http");
    assert_eq!(parsed_shorthand.mode, "mock");
    let parsed_inferred =
        loadcompass::diagnosis::parse_dep_service_spec("wiremock=/tmp/wm.json").unwrap();
    assert_eq!(parsed_inferred.mode, "mock");
    let parsed_explicit =
        loadcompass::diagnosis::parse_dep_service_spec("fake-cache:cache:mock=/tmp/c.json")
            .unwrap();
    assert_eq!(parsed_explicit.kind, "cache");
    assert_eq!(parsed_explicit.mode, "mock");
    let parsed_real_override =
        loadcompass::diagnosis::parse_dep_service_spec("mock-like-svc:http:real=/tmp/s.json")
            .unwrap();
    assert_eq!(parsed_real_override.mode, "real");
    assert!(
        loadcompass::diagnosis::parse_dep_service_spec("wiremock:http:invalid=/tmp/w.json")
            .is_err()
    );

    let dep_mock_hot = json!({
        "schema": 1,
        "level": "L0",
        "run": "dddddddddddddddddddddddddddddddd",
        "source": "prometheus-live",
        "target": {"service": "wiremock", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 1.0, "memory": 512.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.05, 0.99, 1.00, 0.98, 0.99, 0.2, 0.1, 0.05]},
            "memory": {"values": [120.0, 460.0, 495.0, 502.0, 490.0, 480.0, 470.0, 460.0]}
        },
        "diagnostics": {
            "cpu_throttling": [0.0, 0.45, 0.60, 0.55, 0.50, 0.05, 0.0, 0.0],
            "restarts_delta": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        }
    });
    let dep_mock_hot_path = tmp.path().join("dep-wiremock-hot.json");
    write_json_file(&dep_mock_hot_path, &dep_mock_hot);
    let diag_mock_hot_dir = tmp.path().join("diag-mock-hot");
    let mock_hot_code = run_from_args([
        "lc",
        "--lang",
        "zh",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_headroom_path.to_str().unwrap(),
        "--dep-service",
        &format!("wiremock:mock={}", dep_mock_hot_path.to_str().unwrap()),
        "--out",
        diag_mock_hot_dir.to_str().unwrap(),
    ]);
    assert_eq!(mock_hot_code, 3);
    let diag_mock_hot = read_json_file(&diag_mock_hot_dir.join("diagnosis.json"));
    assert_eq!(diag_mock_hot["verdict"], "invalid_measurement");
    assert_eq!(
        diag_mock_hot["hypotheses"][0]["code"],
        "MOCK_DEPENDENCY_SATURATED"
    );
    assert!(!diag_mock_hot["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["code"] == "DEPENDENCY_BOTTLENECK"));
    assert!(diag_mock_hot["counterexamples"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["code"] == "MOCK_DEPENDENCY_SATURATED" && c["severity"] == "invalidates_bound"));
    assert!(diag_mock_hot["retest_plan"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["action"] == "relieve_mock_dependency_fixture"));
    let mock_hot_html_zh = loadcompass::report::render_diagnosis_lang(
        &diag_mock_hot,
        None,
        loadcompass::i18n::Lang::Zh,
    );
    assert_safe_html(&mock_hot_html_zh);
    assert!(mock_hot_html_zh.contains("Mock 依赖夹具过载"));
    assert!(mock_hot_html_zh.contains("wiremock"));

    // Healthy mock Pod does NOT trigger MOCK_DEPENDENCY_SATURATED and clears mock_dependency_unobserved.
    let dep_mock_ok = json!({
        "schema": 1,
        "level": "L0",
        "run": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
        "source": "prometheus-live",
        "target": {"service": "wiremock", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 2.0, "memory": 1024.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.02, 0.06, 0.07, 0.06, 0.05, 0.02, 0.01, 0.01]},
            "memory": {"values": [110.0, 120.0, 125.0, 122.0, 120.0, 118.0, 116.0, 115.0]}
        },
        "diagnostics": {
            "cpu_throttling": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            "restarts_delta": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        }
    });
    let dep_mock_ok_path = tmp.path().join("dep-wiremock-ok.json");
    write_json_file(&dep_mock_ok_path, &dep_mock_ok);
    let diag_mock_ok_dir = tmp.path().join("diag-mock-ok");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_headroom_path.to_str().unwrap(),
        "--dep-service",
        &format!("wiremock:mock={}", dep_mock_ok_path.to_str().unwrap()),
        "--out",
        diag_mock_ok_dir.to_str().unwrap(),
    ]);
    let diag_mock_ok = read_json_file(&diag_mock_ok_dir.join("diagnosis.json"));
    assert!(!diag_mock_ok["counterexamples"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["code"] == "MOCK_DEPENDENCY_SATURATED"));
    assert!(!diag_mock_ok["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|g| g == "mock_dependency_unobserved"));
    let mock_ok_html_en = loadcompass::report::render_diagnosis_lang(
        &diag_mock_ok,
        None,
        loadcompass::i18n::Lang::En,
    );
    assert_safe_html(&mock_ok_html_en);
    assert!(!mock_ok_html_en
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));
}

#[test]
fn trace_backend_outage_surfaces_in_diagnose_and_report() {
    let tmp = TempDir::new("trace-outage");
    let base_dir = repo_root().join("examples/l1.4-synthetic");
    let exec_doc = read_json_file(&base_dir.join("execution.json"));
    let traces_outage = json!({
        "schema": 1,
        "level": "traces",
        "run": exec_doc["run"],
        "target": exec_doc["target"],
        "scenario": exec_doc["scenario"],
        "backend": "tempo",
        "backend_status": "unreachable",
        "backend_error": "HTTP 503 Service Unavailable",
        "queried_traces": 5,
        "found_traces": 0,
        "total_spans": 0,
        "top_spans": [],
        "by_step": {},
        "n_plus_one_suspects": [],
        "traces": [
            {
                "trace_id": "0123456789abcdef0123456789abcdef",
                "step": "list",
                "method": "GET",
                "status": 200,
                "duration_ms": 210.0,
                "ttfb_ms": 205.0,
                "found": false,
                "span_count": 0,
                "top_span": null
            }
        ]
    });
    let traces_path = tmp.path().join("traces-down.json");
    write_json_file(&traces_path, &traces_outage);

    let diag_dir = tmp.path().join("diag-down");
    let _ = run_from_args([
        "lc",
        "--lang",
        "zh",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--traces",
        traces_path.to_str().unwrap(),
        "--out",
        diag_dir.to_str().unwrap(),
    ]);
    let diag = read_json_file(&diag_dir.join("diagnosis.json"));
    assert_eq!(
        diag["facts"]["trace_breakdown"]["backend_status"],
        "unreachable"
    );
    assert_eq!(
        diag["facts"]["trace_breakdown"]["backend_error"],
        "HTTP 503 Service Unavailable"
    );
    assert!(diag["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|g| g == "trace_backend_unavailable"));
    assert!(diag["counterexamples"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["code"] == "TRACE_BACKEND_UNAVAILABLE" && c["severity"] == "limits_conclusion"));

    let html_zh =
        loadcompass::report::render_diagnosis_lang(&diag, None, loadcompass::i18n::Lang::Zh);
    assert_safe_html(&html_zh);
    assert!(html_zh.contains("aside class=\"danger\""));
    assert!(html_zh.contains("HTTP 503 Service Unavailable"));

    let diag_en_dir = tmp.path().join("diag-down-en");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--traces",
        traces_path.to_str().unwrap(),
        "--out",
        diag_en_dir.to_str().unwrap(),
    ]);
    let diag_en = read_json_file(&diag_en_dir.join("diagnosis.json"));
    let html_en =
        loadcompass::report::render_diagnosis_lang(&diag_en, None, loadcompass::i18n::Lang::En);
    assert_safe_html(&html_en);
    assert!(html_en.contains("Tracing backend unavailable"));
    assert!(!html_en
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));
}

#[test]
fn db_engine_diagnostics_detects_mysql_and_postgres_bottlenecks_with_sql_trace_correlation() {
    let tmp = TempDir::new("db-engine-diag");
    let base_dir = repo_root().join("examples/l1.4-synthetic");
    let exec_doc = read_json_file(&base_dir.join("execution.json"));
    let start_ts = exec_doc["window"]["started_unix"].as_i64().unwrap();

    // 1. Target service has ample CPU/memory headroom (bottleneck is inside DB engine)
    let svc_doc = json!({
        "schema": 1,
        "level": "L0",
        "run": "11111111111111111111111111111111",
        "source": "prometheus-live",
        "target": exec_doc["target"],
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 2048.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.2, 0.8, 0.9, 0.85, 0.9, 0.3, 0.2, 0.15]},
            "memory": {"values": [400.0, 500.0, 520.0, 510.0, 500.0, 490.0, 480.0, 470.0]}
        },
        "diagnostics": {
            "cpu_throttling": [0.0, 0.01, 0.01, 0.0, 0.0, 0.0, 0.0, 0.0],
            "restarts_delta": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        }
    });
    let svc_path = tmp.path().join("svc.json");
    write_json_file(&svc_path, &svc_doc);

    // 2. MySQL dependency with severe full-table scans, disk tmp spills, and row-lock waits
    let mysql_bad = json!({
        "schema": 1,
        "level": "L0",
        "run": "22222222222222222222222222222222",
        "source": "prometheus-live",
        "target": {"service": "mysql", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 2048.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.1, 1.8, 2.2, 2.1, 1.9, 0.3, 0.1, 0.1]},
            "memory": {"values": [500.0, 620.0, 640.0, 630.0, 625.0, 610.0, 600.0, 595.0]}
        },
        "diagnostics": {
            "cpu_throttling": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            "restarts_delta": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            "host_node_iowait_ratio": [0.01, 0.04, 0.05, 0.04, 0.03, 0.01, 0.01, 0.01],
            "db_engine": {
                "engine": "mysql",
                "connections_active_ratio": [0.1, 0.55, 0.62, 0.60, 0.58, 0.2, 0.1, 0.1],
                "threads_running": [1.0, 38.0, 52.0, 48.0, 44.0, 3.0, 1.0, 1.0],
                "full_scan_rows_per_sec": [100.0, 420000.0, 890000.0, 750000.0, 610000.0, 500.0, 100.0, 100.0],
                "disk_tmp_spills_per_sec": [0.0, 28.0, 45.5, 41.0, 36.0, 0.0, 0.0, 0.0],
                "lock_wait_ms_per_sec": [0.0, 380.0, 620.0, 510.0, 440.0, 0.0, 0.0, 0.0],
                "disk_fsyncs_per_sec": [2.0, 110.0, 130.0, 120.0, 115.0, 5.0, 2.0, 2.0],
                "commits_per_sec": [5.0, 180.0, 210.0, 200.0, 195.0, 10.0, 5.0, 5.0]
            }
        }
    });
    let mysql_bad_path = tmp.path().join("dep-mysql-bad.json");
    write_json_file(&mysql_bad_path, &mysql_bad);

    // 3. Distributed trace breakdown with a dominant DB SQL span for cross-correlation
    let traces_doc = json!({
        "schema": 1,
        "level": "traces",
        "run": exec_doc["run"],
        "target": exec_doc["target"],
        "scenario": exec_doc["scenario"],
        "backend": "tempo",
        "backend_status": "ok",
        "queried_traces": 5,
        "found_traces": 5,
        "total_spans": 120,
        "top_spans": [
            {
                "operation": "SELECT workflow_task_attempt JOIN workflow_task",
                "service": "orders-api",
                "kind": "db",
                "calls_per_trace": 8.0,
                "single_p50_ms": 140.0,
                "single_p95_ms": 380.0,
                "avg_total_per_trace_ms": 1120.0,
                "share_of_trace": 0.68
            }
        ],
        "by_step": {},
        "n_plus_one_suspects": [],
        "traces": []
    });
    let traces_path = tmp.path().join("traces-sql.json");
    write_json_file(&traces_path, &traces_doc);

    let diag_zh_dir = tmp.path().join("diag-mysql-zh");
    let _ = run_from_args([
        "lc",
        "--lang",
        "zh",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_path.to_str().unwrap(),
        "--dep-service",
        &format!("mysql:db={}", mysql_bad_path.to_str().unwrap()),
        "--traces",
        traces_path.to_str().unwrap(),
        "--out",
        diag_zh_dir.to_str().unwrap(),
    ]);
    let diag_zh = read_json_file(&diag_zh_dir.join("diagnosis.json"));
    let hyps = diag_zh["hypotheses"].as_array().unwrap();
    let db_hyp = hyps
        .iter()
        .find(|h| h["code"] == "DB_ENGINE_BOTTLENECK")
        .expect("expected DB_ENGINE_BOTTLENECK hypothesis");
    assert!(db_hyp["summary"]
        .as_str()
        .unwrap()
        .contains("SELECT workflow_task_attempt JOIN workflow_task"));
    let levers = diag_zh["tuning_recommendations"].as_array().unwrap();
    assert!(levers.iter().any(|l| l["category"] == "database_engine"));

    let html_zh =
        loadcompass::report::render_diagnosis_lang(&diag_zh, None, loadcompass::i18n::Lang::Zh);
    assert_safe_html(&html_zh);
    assert!(html_zh.contains("数据库引擎"));
    assert!(html_zh.contains("SELECT workflow_task_attempt JOIN workflow_task"));

    // 4. PostgreSQL dependency with high host iowait + fsyncs + deadlocks (EN report, zero Chinese)
    let pg_bad = json!({
        "schema": 1,
        "level": "L0",
        "run": "33333333333333333333333333333333",
        "source": "prometheus-live",
        "target": {"service": "orders-pg", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 4096.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.1, 0.9, 1.0, 0.95, 0.9, 0.2, 0.1, 0.1]},
            "memory": {"values": [900.0, 1024.0, 1050.0, 1040.0, 1020.0, 980.0, 960.0, 950.0]}
        },
        "diagnostics": {
            "cpu_throttling": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            "restarts_delta": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            "host_node_iowait_ratio": [0.01, 0.22, 0.28, 0.25, 0.19, 0.02, 0.01, 0.01],
            "db_engine": {
                "engine": "postgresql",
                "connections_active_ratio": [0.1, 0.88, 0.92, 0.90, 0.86, 0.2, 0.1, 0.1],
                "full_scan_rows_per_sec": [50.0, 400.0, 500.0, 450.0, 420.0, 50.0, 50.0, 50.0],
                "disk_tmp_spills_per_sec": [0.0, 1.0, 2.0, 1.5, 1.0, 0.0, 0.0, 0.0],
                "lock_wait_ms_per_sec": [0.0, 50.0, 80.0, 60.0, 40.0, 0.0, 0.0, 0.0],
                "disk_fsyncs_per_sec": [5.0, 280.0, 340.0, 310.0, 290.0, 10.0, 5.0, 5.0],
                "deadlocks_per_sec": [0.0, 0.2, 0.4, 0.2, 0.0, 0.0, 0.0, 0.0]
            }
        }
    });
    let pg_bad_path = tmp.path().join("dep-pg-bad.json");
    write_json_file(&pg_bad_path, &pg_bad);

    let diag_pg_dir = tmp.path().join("diag-pg-en");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_path.to_str().unwrap(),
        "--dep-service",
        &format!("orders-pg:db={}", pg_bad_path.to_str().unwrap()),
        "--out",
        diag_pg_dir.to_str().unwrap(),
    ]);
    let diag_pg = read_json_file(&diag_pg_dir.join("diagnosis.json"));
    assert!(diag_pg["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["code"] == "DB_ENGINE_BOTTLENECK"));
    let html_pg_en =
        loadcompass::report::render_diagnosis_lang(&diag_pg, None, loadcompass::i18n::Lang::En);
    assert_safe_html(&html_pg_en);
    assert!(html_pg_en.contains("postgresql"));
    assert!(html_pg_en.contains("Database Engine"));
    assert!(!html_pg_en
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));

    // 5. Healthy DB engine emits no DB_ENGINE_BOTTLENECK hypothesis
    let mysql_ok = json!({
        "schema": 1,
        "level": "L0",
        "run": "44444444444444444444444444444444",
        "source": "prometheus-live",
        "target": {"service": "mysql", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 2048.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.1, 0.5, 0.6, 0.55, 0.5, 0.2, 0.1, 0.1]},
            "memory": {"values": [500.0, 520.0, 525.0, 522.0, 520.0, 515.0, 510.0, 505.0]}
        },
        "diagnostics": {
            "cpu_throttling": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            "restarts_delta": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            "host_node_iowait_ratio": [0.01, 0.02, 0.02, 0.02, 0.01, 0.01, 0.01, 0.01],
            "db_engine": {
                "engine": "mysql",
                "connections_active_ratio": [0.1, 0.25, 0.28, 0.26, 0.24, 0.1, 0.1, 0.1],
                "full_scan_rows_per_sec": [10.0, 200.0, 250.0, 210.0, 180.0, 10.0, 10.0, 10.0],
                "disk_tmp_spills_per_sec": [0.0, 0.0, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0],
                "lock_wait_ms_per_sec": [0.0, 5.0, 8.0, 6.0, 4.0, 0.0, 0.0, 0.0],
                "disk_fsyncs_per_sec": [2.0, 40.0, 45.0, 42.0, 38.0, 4.0, 2.0, 2.0]
            }
        }
    });
    let mysql_ok_path = tmp.path().join("dep-mysql-ok.json");
    write_json_file(&mysql_ok_path, &mysql_ok);
    let diag_ok_dir = tmp.path().join("diag-mysql-ok");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_path.to_str().unwrap(),
        "--dep-service",
        &format!("mysql:db={}", mysql_ok_path.to_str().unwrap()),
        "--out",
        diag_ok_dir.to_str().unwrap(),
    ]);
    let diag_ok = read_json_file(&diag_ok_dir.join("diagnosis.json"));
    assert!(!diag_ok["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["code"] == "DB_ENGINE_BOTTLENECK"));
    let html_ok_en =
        loadcompass::report::render_diagnosis_lang(&diag_ok, None, loadcompass::i18n::Lang::En);
    assert_safe_html(&html_ok_en);
    assert!(html_ok_en.contains("✓ DB engine"));
}

#[test]
fn collect_auto_filters_sidecars_headless_prometheus_and_short_window_sampling() {
    use loadcompass::cluster::{collect_with, CollectArgs};
    let tmp = TempDir::new("m2-4-collect-filter");
    let kubeconfig = tmp.path().join("kube.yml");
    fs::write(&kubeconfig, "apiVersion: v1\nkind: Config\n").unwrap();

    let deployment = json!({
        "kind": "Deployment",
        "metadata": {
            "name": "order-api",
            "namespace": "staging",
            "uid": "dep-uid-1",
            "annotations": {"deployment.kubernetes.io/revision": "7"}
        },
        "spec": {
            "replicas": 2,
            "selector": {"matchLabels": {"app": "order-api"}},
            "template": {
                "spec": {
                    "containers": [
                        {
                            "name": "order-api",
                            "resources": {
                                "requests": {"cpu": "500m", "memory": "512Mi"},
                                "limits": {"cpu": "2", "memory": "2Gi"}
                            }
                        },
                        {"name": "misrouting-guard"},
                        {"name": "cleanup-harness"},
                        {"name": "istio-proxy"}
                    ]
                }
            }
        },
        "status": {"readyReplicas": 2, "availableReplicas": 2}
    });

    let prom_services = json!({
        "items": [
            {
                "metadata": {
                    "name": "kube-prometheus-stack-alertmanager",
                    "namespace": "monitoring",
                    "labels": {"app.kubernetes.io/name": "prometheus"}
                },
                "spec": {
                    "type": "ClusterIP",
                    "clusterIP": "10.96.0.10",
                    "selector": {"app": "alertmanager"},
                    "ports": [{"port": 9090, "protocol": "TCP"}]
                }
            },
            {
                "metadata": {
                    "name": "prometheus-operated",
                    "namespace": "monitoring",
                    "labels": {"app.kubernetes.io/name": "prometheus"}
                },
                "spec": {
                    "type": "ClusterIP",
                    "clusterIP": "None",
                    "selector": {"app": "prometheus"},
                    "ports": [{"port": 9090, "protocol": "TCP"}]
                }
            },
            {
                "metadata": {
                    "name": "kube-prometheus-stack-prometheus",
                    "namespace": "monitoring",
                    "labels": {"app.kubernetes.io/name": "prometheus"}
                },
                "spec": {
                    "type": "ClusterIP",
                    "clusterIP": "10.96.0.20",
                    "selector": {"app": "prometheus"},
                    "ports": [{"port": 9090, "protocol": "TCP"}]
                }
            }
        ]
    });

    let now = chrono::Utc::now().timestamp();
    let step = 10_i64;
    let end = (now / step) * step;
    let start = end - 120;

    let mock_get = |_args: &CollectArgs,
                    path: &str,
                    _label: &str|
     -> loadcompass::observations::Result<Value> {
        if path.ends_with("/deployments") {
            return Ok(json!({"items": [deployment.clone()]}));
        }
        if path.ends_with("/deployments/order-api") {
            return Ok(deployment.clone());
        }
        if path == "/api/v1/namespaces/monitoring/services" {
            return Ok(prom_services.clone());
        }
        if path.contains("http:kube-prometheus-stack-prometheus:9090/proxy/api/v1/query_range?") {
            let qs = path.split('?').nth(1).unwrap_or("");
            let (mut s, mut e, mut st) = (start, end, step);
            for pair in qs.split('&') {
                let mut kv = pair.splitn(2, '=');
                match (kv.next(), kv.next()) {
                    (Some("start"), Some(v)) => s = v.parse().unwrap_or(s),
                    (Some("end"), Some(v)) => e = v.parse().unwrap_or(e),
                    (Some("step"), Some(v)) => st = v.parse().unwrap_or(st),
                    _ => {}
                }
            }
            let count = ((e - s) / st + 1).max(1) as usize;
            let vals = |v: &str| -> Vec<Value> {
                (0..count).map(|i| json!([s + i as i64 * st, v])).collect()
            };
            if path.contains("container_cpu_usage_seconds_total") {
                return Ok(json!({
                    "status": "success",
                    "data": {"resultType": "matrix", "result": [{
                        "metric": {"namespace": "staging", "pod": "order-api-abc", "container": "order-api"},
                        "values": vals("0.45")
                    }]}
                }));
            }
            if path.contains("container_memory_working_set_bytes") {
                return Ok(json!({
                    "status": "success",
                    "data": {"resultType": "matrix", "result": [{
                        "metric": {"namespace": "staging", "pod": "order-api-abc", "container": "order-api"},
                        "values": vals("536870912")
                    }]}
                }));
            }
            if path.contains("kube_deployment_spec_replicas") {
                return Ok(json!({
                    "status": "success",
                    "data": {"resultType": "matrix", "result": [{
                        "metric": {"namespace": "staging"},
                        "values": vals("2")
                    }]}
                }));
            }
            if path.contains("kube_pod_owner") {
                return Ok(json!({
                    "status": "success",
                    "data": {"resultType": "matrix", "result": [{
                        "metric": {"namespace": "staging", "pod": "order-api-abc"},
                        "values": vals("1")
                    }]}
                }));
            }
            return Ok(
                json!({"status": "success", "data": {"resultType": "matrix", "result": []}}),
            );
        }
        Err(loadcompass::observations::InputError(format!(
            "unexpected path: {path}"
        )))
    };

    // 1. Auto-filters known sidecars + headless prometheus-operated + alertmanager, and supports --minutes 2 --step-seconds 10.
    let args = CollectArgs {
        kubeconfig: kubeconfig.clone(),
        context: None,
        environment: "staging".into(),
        namespace: "staging".into(),
        deployment: None,
        container: None,
        days: None,
        minutes: Some(2),
        step_seconds: Some(10),
        diagnostics: false,
        prom_namespace: Some("monitoring".into()),
        prom_service: None,
        cluster: None,
        service: None,
        qps_counter: None,
        backlog_gauge: None,
        signal_profiles: Vec::new(),
    };
    let (cfg, raw) = collect_with(&args, mock_get).expect("auto-filtered collect succeeds");
    assert_eq!(cfg["container"], "order-api");
    assert_eq!(cfg["range"]["step_seconds"], 10);
    assert_eq!(raw.source, "prometheus-live");

    // 2. Multi-app Pod (two non-sidecar containers) still refuses without --container.
    let two_app_dep = json!({
        "kind": "Deployment",
        "metadata": {"name": "dual-app", "namespace": "staging", "uid": "dep-uid-2"},
        "spec": {
            "replicas": 1,
            "template": {
                "spec": {
                    "containers": [
                        {"name": "api"},
                        {"name": "worker"},
                        {"name": "istio-proxy"}
                    ]
                }
            }
        }
    });
    let err = match collect_with(&args, |_a, path, _l| {
        if path.ends_with("/deployments") {
            Ok(json!({"items": [two_app_dep.clone()]}))
        } else {
            Err(loadcompass::observations::InputError("unused".into()))
        }
    }) {
        Err(e) => e,
        Ok(_) => panic!("expected ambiguity error for multi-app Pod"),
    };
    assert!(err
        .to_string()
        .contains("unable to uniquely identify container"));

    // 3. Healthy 60s steady window with step=15s (4/4 complete resource samples) does not falsely trigger SERVICE_COARSE_SAMPLING,
    // while genuinely coarse step=30s (only 2 samples in load window) still triggers SERVICE_COARSE_SAMPLING.
    let base_dir = repo_root().join("examples/l1.4-synthetic");
    let run_dir = tmp.path().join("run-60s");
    fs::create_dir_all(&run_dir).unwrap();
    let mut exec_doc = read_json_file(&base_dir.join("execution.json"));
    let mut metrics_doc = read_json_file(&base_dir.join("metrics.json"));
    let start_ts = exec_doc["window"]["started_unix"].as_i64().unwrap();
    let end_ts = start_ts + 60;
    exec_doc["load"]["duration_seconds"] = json!(60);
    exec_doc["window"]["started_at"] =
        json!(chrono::DateTime::<chrono::Utc>::from_timestamp(start_ts, 0)
            .unwrap()
            .to_rfc3339());
    exec_doc["window"]["ended_at"] =
        json!(chrono::DateTime::<chrono::Utc>::from_timestamp(end_ts, 0)
            .unwrap()
            .to_rfc3339());
    exec_doc["window"]["ended_unix"] = json!(end_ts);
    exec_doc["window"]["actual_duration_seconds"] = json!(60.0);
    metrics_doc["ended_unix"] = json!(end_ts);
    if let Some(first_bucket) = metrics_doc["buckets"]
        .as_array()
        .and_then(|a| a.first())
        .cloned()
    {
        let buckets: Vec<Value> = (0..60)
            .map(|i| {
                let mut b = first_bucket.clone();
                b["ts"] = json!(start_ts + i);
                b
            })
            .collect();
        metrics_doc["buckets"] = json!(buckets);
    }
    let exec_path = run_dir.join("execution.json");
    write_json_file(&exec_path, &exec_doc);
    write_json_file(&run_dir.join("metrics.json"), &metrics_doc);

    // Offset start by -10s so step=15s lands on [start+5, start+20, start+35, start+50] -> exactly 4/4 points in 60s window.
    let svc_15s = json!({
        "schema": 1,
        "level": "L0",
        "run": "55555555555555555555555555555555",
        "source": "prometheus-live",
        "target": exec_doc["target"],
        "range": {"start": start_ts - 10, "end": end_ts + 20, "step_seconds": 15},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 2.0, "memory": 1024.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.1, 0.5, 0.55, 0.52, 0.50, 0.12, 0.1]},
            "memory": {"values": [300.0, 340.0, 345.0, 342.0, 340.0, 310.0, 305.0]}
        },
        "diagnostics": {
            "cpu_throttling": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            "restarts_delta": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        }
    });
    let svc_15s_path = tmp.path().join("svc-15s.json");
    write_json_file(&svc_15s_path, &svc_15s);
    let diag_15s_dir = tmp.path().join("diag-15s");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        exec_path.to_str().unwrap(),
        "--service",
        svc_15s_path.to_str().unwrap(),
        "--out",
        diag_15s_dir.to_str().unwrap(),
    ]);
    let diag_15s = read_json_file(&diag_15s_dir.join("diagnosis.json"));
    assert_eq!(
        diag_15s["facts"]["service"]["metrics"]["cpu"]["observed"],
        4
    );
    assert!(
        !diag_15s["counterexamples"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "SERVICE_COARSE_SAMPLING"),
        "healthy 60s window at 15s step (4/4 samples) should not falsely trigger SERVICE_COARSE_SAMPLING: {}",
        diag_15s["counterexamples"]
    );

    // Coarse step=30s with only 2 samples inside 60s window must still trigger SERVICE_COARSE_SAMPLING.
    let svc_30s = json!({
        "schema": 1,
        "level": "L0",
        "run": "66666666666666666666666666666666",
        "source": "prometheus-live",
        "target": exec_doc["target"],
        "range": {"start": start_ts - 15, "end": end_ts + 15, "step_seconds": 30},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 2.0, "memory": 1024.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.1, 0.5, 0.52, 0.1]},
            "memory": {"values": [300.0, 340.0, 342.0, 305.0]}
        }
    });
    let svc_30s_path = tmp.path().join("svc-30s.json");
    write_json_file(&svc_30s_path, &svc_30s);
    let diag_30s_dir = tmp.path().join("diag-30s");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        exec_path.to_str().unwrap(),
        "--service",
        svc_30s_path.to_str().unwrap(),
        "--out",
        diag_30s_dir.to_str().unwrap(),
    ]);
    let diag_30s = read_json_file(&diag_30s_dir.join("diagnosis.json"));
    assert!(
        diag_30s["counterexamples"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "SERVICE_COARSE_SAMPLING"),
        "coarse 30s step with only 2 samples must still trigger SERVICE_COARSE_SAMPLING"
    );
}

#[test]
fn discover_stepped_ceiling_stops_on_live_host_cpu_guard_and_enforces_remote_gate() {
    let tmp = TempDir::new("m2-1-discover");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let total_reqs = Arc::new(AtomicUsize::new(0));
    let reqs_for_app = Arc::clone(&total_reqs);

    // Target loopback HTTP server
    let (app_addr, app_handle) = rt.block_on(spawn_server(move |req| {
        let reqs = Arc::clone(&reqs_for_app);
        async move {
            if req.uri().path().starts_with("/products") {
                reqs.fetch_add(1, Ordering::SeqCst);
                json_resp(StatusCode::OK, json!({"items": [{"id": 1}]}))
            } else {
                json_resp(StatusCode::NOT_FOUND, json!({"error": "not_found"}))
            }
        }
    }));

    // Mock Prometheus instant-query server whose synthetic host CPU escalates with cumulative load:
    // Tier 1 (10 RPS * 2s = 20 reqs) -> host CPU 0.45
    // Tier 2 (25 RPS * 2s = 50 reqs, cum ~70) -> host CPU 0.68
    // Tier 3 (45 RPS * 2s, cum > 75) -> host CPU 0.91 (>= 0.85 guard!)
    let reqs_for_prom = Arc::clone(&total_reqs);
    let (prom_addr, prom_handle) = rt.block_on(spawn_server(move |req| {
        let reqs = Arc::clone(&reqs_for_prom);
        async move {
            let full = req
                .uri()
                .path_and_query()
                .map(|pq| pq.as_str())
                .unwrap_or("")
                .to_string();
            let count = reqs.load(Ordering::SeqCst);
            let (host_cpu, pod_cpu, pod_mem_ratio, pod_mem_mib) = if count <= 25 {
                ("0.45", "0.30", "0.40", "409.6")
            } else if count <= 75 {
                ("0.68", "0.65", "0.52", "532.5")
            } else {
                ("0.91", "1.20", "0.64", "655.4")
            };
            let value = if full.contains("node_cpu_seconds_total") {
                host_cpu
            } else if full.contains("kube_pod_container_resource_limits") {
                pod_mem_ratio
            } else if full.contains("container_cpu_usage_seconds_total") {
                pod_cpu
            } else if full.contains("container_memory_working_set_bytes") {
                pod_mem_mib
            } else {
                "0.0"
            };
            json_resp(
                StatusCode::OK,
                json!({
                    "status": "success",
                    "data": {
                        "resultType": "vector",
                        "result": [{
                            "metric": {"instance": "node-1"},
                            "value": [1735689600, value]
                        }]
                    }
                }),
            )
        }
    }));

    // Use the ready L1 plan for `browse` (/products)
    let plan_json = repo_root().join("examples/l1.2-ready-plan.json");

    // 1. Live stepped discovery stops cleanly on Tier 3 when host CPU >= 0.85, skipping Tier 4.
    let disc_dir = tmp.path().join("discover-live");
    let code = run_from_args([
        "lc",
        "--lang",
        "en",
        "discover",
        "--plan",
        plan_json.to_str().unwrap(),
        "--scenario",
        "browse",
        "--base-url",
        &format!("http://{app_addr}"),
        "--rates",
        "10,25,45,70",
        "--step-duration",
        "2",
        "--cooldown-seconds",
        "0",
        "--poll-interval",
        "0.2",
        "--max-error-rate",
        "0.05",
        "--max-stale-seconds",
        "5",
        "--max-host-cpu-ratio",
        "0.85",
        "--max-pod-memory-ratio",
        "0.80",
        "--telemetry-url",
        &format!("http://{prom_addr}"),
        "--out",
        disc_dir.to_str().unwrap(),
    ]);
    assert_eq!(code, 0);

    let doc = read_json_file(&disc_dir.join("discovery.json"));
    assert_eq!(doc["status"], "knee_detected");
    assert_eq!(doc["stop_reason"], "host_cpu_guard");
    let tiers = doc["tiers"].as_array().unwrap();
    assert_eq!(
        tiers.len(),
        3,
        "tier 4 (70 RPS) must not run after tier 3 trips host_cpu_guard"
    );
    assert_eq!(tiers[0]["health"], "healthy");
    assert_eq!(tiers[1]["health"], "healthy");
    assert_eq!(tiers[2]["health"], "breached");
    assert_eq!(tiers[2]["knee_reason"], "host_cpu_guard");
    assert_eq!(doc["sweet_spot"]["tier"], 2);
    assert_eq!(doc["saturation_knee"]["tier"], 3);
    assert!(doc["sizing_basis"]["single_replica_sweet_spot_rps"]
        .as_f64()
        .is_some_and(|v| v > 15.0));
    assert!(disc_dir.join("tier-01/execution.json").is_file());
    assert!(disc_dir.join("tier-02/execution.json").is_file());
    assert!(disc_dir.join("tier-03/execution.json").is_file());
    assert!(!disc_dir.join("tier-04").exists());
    let md_en = fs::read_to_string(disc_dir.join("discovery.md")).unwrap();
    assert!(md_en.contains("Sweet Spot"));
    assert!(md_en.contains("Saturation Knee"));
    assert!(md_en.contains("host CPU backpressure guard tripped"));

    // 2. Remote discovery > 50 RPS without a live server guard MUST be rejected.
    let remote_refused = tmp.path().join("discover-remote-refused");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "discover",
            "--plan",
            plan_json.to_str().unwrap(),
            "--scenario",
            "browse",
            "--base-url",
            "https://staging-api.example.internal",
            "--allow-remote-host",
            "staging-api.example.internal",
            "--rates",
            "40,80",
            "--step-duration",
            "2",
            "--max-error-rate",
            "0.05",
            "--max-stale-seconds",
            "5",
            "--dry-run",
            "--out",
            remote_refused.to_str().unwrap(),
        ]),
        2
    );

    // 3. Remote discovery > 50 RPS WITH live host CPU guard + telemetry URL passes dry-run in ZH.
    let remote_ok = tmp.path().join("discover-remote-ok");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "zh",
            "discover",
            "--plan",
            plan_json.to_str().unwrap(),
            "--scenario",
            "browse",
            "--base-url",
            "https://staging-api.example.internal",
            "--allow-remote-host",
            "staging-api.example.internal",
            "--rates",
            "40,80,120",
            "--step-duration",
            "2",
            "--max-error-rate",
            "0.05",
            "--max-stale-seconds",
            "5",
            "--max-host-cpu-ratio",
            "0.85",
            "--telemetry-url",
            &format!("http://{prom_addr}"),
            "--dry-run",
            "--out",
            remote_ok.to_str().unwrap(),
        ]),
        0
    );
    let md_zh = fs::read_to_string(remote_ok.join("discovery.md")).unwrap();
    assert!(md_zh.contains("阶梯摸顶压测报告"));

    // 4. Specifying --max-host-cpu-ratio without --telemetry-url or --kubeconfig is rejected.
    let no_tel = tmp.path().join("discover-no-tel");
    assert_eq!(
        run_from_args([
            "lc",
            "discover",
            "--plan",
            plan_json.to_str().unwrap(),
            "--scenario",
            "browse",
            "--base-url",
            &format!("http://{app_addr}"),
            "--rates",
            "10,20",
            "--max-host-cpu-ratio",
            "0.85",
            "--out",
            no_tel.to_str().unwrap(),
        ]),
        2
    );

    app_handle.abort();
    prom_handle.abort();
}

#[test]
fn m2_2_concurrent_mixed_l1_l2_workloads_and_stateful_multiphase_id_handoff() {
    let tmp = TempDir::new("m2-2-mixed-phased");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    // Shared stateful mock server supporting:
    // - L1 reads: GET /items, GET /items/detail
    // - L2 async orders: POST /orders -> GET /orders/{id} (DONE)
    // - L2 stateful env lifecycle: POST /envs -> POST /envs/{id}/stop -> DELETE /envs/{id} + GET /envs/{id}/status
    // - Misrouting probe (requires X-LoadCompass-Run header), cleanup, and residue check
    #[derive(Default)]
    struct ServerState {
        next_id: usize,
        orders: HashMap<String, String>,
        envs: HashMap<String, String>,
        stopped_envs: usize,
        deleted_envs: usize,
    }
    let state = Arc::new(Mutex::new(ServerState::default()));
    let state_c = Arc::clone(&state);

    let (addr, server_handle) = rt.block_on(spawn_server(move |req| {
        let st = Arc::clone(&state_c);
        async move {
            let method = req.method().as_str().to_string();
            let path = req.uri().path().to_string();
            let has_marker = req
                .headers()
                .get("x-loadcompass-run")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|s| !s.is_empty());

            // Read endpoints
            if method == "GET" && path == "/items" {
                return json_resp(StatusCode::OK, json!({"items": [{"id": 1}, {"id": 2}]}));
            }
            if method == "GET" && path == "/items/detail" {
                return json_resp(StatusCode::OK, json!({"id": 1, "status": "ok"}));
            }

            // Misrouting guard on all write endpoints
            if matches!(method.as_str(), "POST" | "DELETE") && !has_marker {
                return json_resp(StatusCode::FORBIDDEN, json!({"error": "missing_marker"}));
            }

            // Cleanup & residue endpoints
            if method == "DELETE" && path.starts_with("/test-cleanup/") {
                let mut g = st.lock().unwrap();
                g.orders.clear();
                g.envs.retain(|_, v| v != "DELETED");
                g.envs.clear();
                return json_resp(StatusCode::OK, json!({"cleaned": true}));
            }
            if method == "GET" && path.starts_with("/test-residue/") {
                let g = st.lock().unwrap();
                let remaining =
                    g.orders.len() + g.envs.values().filter(|s| *s != "DELETED").count();
                return json_resp(StatusCode::OK, json!({"remaining": remaining}));
            }

            // Mixed workload async order creation
            if method == "POST" && path == "/orders" {
                let mut g = st.lock().unwrap();
                g.next_id += 1;
                let id = format!("ord-{}", g.next_id);
                g.orders.insert(id.clone(), "DONE".into());
                return json_resp(
                    StatusCode::ACCEPTED,
                    json!({"job_id": id, "accepted": true}),
                );
            }
            if method == "GET" && path.starts_with("/orders/") {
                let id = path.trim_start_matches("/orders/");
                let g = st.lock().unwrap();
                if let Some(status) = g.orders.get(id) {
                    return json_resp(StatusCode::OK, json!({"id": id, "status": status}));
                }
                return json_resp(StatusCode::NOT_FOUND, json!({"error": "unknown_order"}));
            }

            // Stateful lifecycle endpoints: CREATE -> STOP -> DELETE
            if method == "POST" && path == "/envs" {
                let mut g = st.lock().unwrap();
                g.next_id += 1;
                let id = format!("env-{}", g.next_id);
                g.envs.insert(id.clone(), "READY".into());
                return json_resp(
                    StatusCode::ACCEPTED,
                    json!({"env_id": id, "accepted": true}),
                );
            }
            if method == "POST" && path.starts_with("/envs/") && path.ends_with("/stop") {
                let id = path.trim_start_matches("/envs/").trim_end_matches("/stop");
                let mut g = st.lock().unwrap();
                if g.envs.get(id).map(String::as_str) == Some("READY") {
                    g.envs.insert(id.to_string(), "STOPPED".into());
                    g.stopped_envs += 1;
                    return json_resp(
                        StatusCode::ACCEPTED,
                        json!({"env_id": id, "action": "stop"}),
                    );
                }
                return json_resp(
                    StatusCode::CONFLICT,
                    json!({"error": "invalid_state_for_stop"}),
                );
            }
            if method == "DELETE" && path.starts_with("/envs/") {
                let id = path.trim_start_matches("/envs/");
                let mut g = st.lock().unwrap();
                if g.envs.get(id).map(String::as_str) == Some("STOPPED") {
                    g.envs.insert(id.to_string(), "DELETED".into());
                    g.deleted_envs += 1;
                    return json_resp(
                        StatusCode::ACCEPTED,
                        json!({"env_id": id, "action": "delete"}),
                    );
                }
                return json_resp(
                    StatusCode::CONFLICT,
                    json!({"error": "invalid_state_for_delete"}),
                );
            }
            if method == "GET" && path.starts_with("/envs/") && path.ends_with("/status") {
                let id = path
                    .trim_start_matches("/envs/")
                    .trim_end_matches("/status");
                let g = st.lock().unwrap();
                if let Some(status) = g.envs.get(id) {
                    return json_resp(StatusCode::OK, json!({"env_id": id, "status": status}));
                }
                return json_resp(StatusCode::NOT_FOUND, json!({"error": "unknown_env"}));
            }

            json_resp(StatusCode::NOT_FOUND, json!({"error": "not_found"}))
        }
    }));

    let isolation = json!({
        "marker_header": "X-LoadCompass-Run",
        "dependencies": {
            "credentials": "isolated",
            "database": "isolated",
            "cache": "isolated",
            "queue": "mock",
            "scheduler": "isolated",
            "external_calls": "mock"
        },
        "misrouting_probe": {
            "method": "POST",
            "path": "/orders",
            "body": {"item": "probe"},
            "expect_status": [403]
        },
        "cleanup": {
            "method": "DELETE",
            "path": "/test-cleanup/{{run_id}}",
            "expect_status": [200]
        },
        "residue_check": {
            "method": "GET",
            "path": "/test-residue/{{run_id}}",
            "expect_status": 200,
            "expect_zero_path": "$.remaining"
        }
    });

    // Part 1: Concurrent mixed L1 read + L2 async write workloads in one scenario
    let mixed_spec = json!({
        "schema": 1,
        "level": "L2",
        "target": {"service": "order-svc", "environment": "lab", "revision": "v2"},
        "load": {
            "iterations_per_second": 20,
            "duration_seconds": 2,
            "max_total_requests": 500,
            "max_concurrency": 32,
            "retries": 0,
            "redirects": 0,
            "drain_timeout_seconds": 15
        },
        "isolation": isolation,
        "scenarios": [{
            "name": "mixed_rw",
            "workloads": [
                {
                    "name": "read_mix",
                    "iterations_per_second": 15,
                    "duration_seconds": 2,
                    "selection": "weighted",
                    "steps": [
                        {
                            "name": "list-items",
                            "method": "GET",
                            "path": "/items",
                            "effect": "read",
                            "weight": 70,
                            "assertions": [
                                {"kind": "status", "equals": 200},
                                {"kind": "json_type", "path": "$.items", "equals": "array"}
                            ]
                        },
                        {
                            "name": "item-detail",
                            "method": "GET",
                            "path": "/items/detail",
                            "effect": "read",
                            "weight": 30,
                            "assertions": [
                                {"kind": "status", "equals": 200},
                                {"kind": "json_value", "path": "$.status", "equals": "ok"}
                            ]
                        }
                    ]
                },
                {
                    "name": "async_create",
                    "iterations_per_second": 5,
                    "duration_seconds": 2,
                    "steps": [{
                        "name": "create-order",
                        "method": "POST",
                        "path": "/orders",
                        "effect": "async",
                        "body": {"run": "{{run_id}}", "seq": "{{iter}}"},
                        "assertions": [
                            {"kind": "status", "equals": 202},
                            {"kind": "json_value", "path": "$.accepted", "equals": true}
                        ],
                        "extract": {"job_id": "$.job_id"},
                        "poll": {
                            "path": "/orders/{{extracted.job_id}}",
                            "interval_ms": 50,
                            "timeout_ms": 3000,
                            "status_path": "$.status",
                            "done_values": ["DONE"],
                            "failed_values": ["FAILED"]
                        }
                    }]
                }
            ]
        }]
    });
    let mixed_spec_path = tmp.path().join("mixed-spec.json");
    write_json_file(&mixed_spec_path, &mixed_spec);
    let mixed_plan_dir = tmp.path().join("mixed-plan");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "plan",
            "--spec",
            mixed_spec_path.to_str().unwrap(),
            "--out",
            mixed_plan_dir.to_str().unwrap(),
        ]),
        0
    );
    let mixed_run_dir = tmp.path().join("mixed-run");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "run",
            "--plan",
            mixed_plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "mixed_rw",
            "--base-url",
            &format!("http://{addr}"),
            "--max-error-rate",
            "0.05",
            "--max-stale-seconds",
            "5",
            "--out",
            mixed_run_dir.to_str().unwrap(),
        ]),
        0
    );
    let mixed_exec = read_json_file(&mixed_run_dir.join("execution.json"));
    assert_eq!(mixed_exec["status"], "passed");
    assert_eq!(mixed_exec["l2_lifecycle"]["residue_check"]["remaining"], 0);
    let by_wl = mixed_exec["summary"]["by_workload"].as_array().unwrap();
    assert_eq!(by_wl.len(), 2);
    assert_eq!(by_wl[0]["name"], "read_mix");
    assert_eq!(by_wl[0]["completed_iterations"], 30);
    assert_eq!(by_wl[1]["name"], "async_create");
    assert_eq!(by_wl[1]["completed_iterations"], 10);
    assert_eq!(mixed_exec["summary"]["l2_metrics"]["terminal_ok"], 10);
    assert_eq!(mixed_exec["summary"]["l2_metrics"]["terminal_failed"], 0);

    // Diagnose accepts mixed workload execution cleanly and preserves facts.by_workload
    let mixed_diag_dir = tmp.path().join("mixed-diag");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        mixed_run_dir.join("execution.json").to_str().unwrap(),
        "--out",
        mixed_diag_dir.to_str().unwrap(),
    ]);
    let mixed_diag = read_json_file(&mixed_diag_dir.join("diagnosis.json"));
    assert_eq!(
        mixed_diag["facts"]["by_workload"].as_array().unwrap().len(),
        2
    );

    // Part 2: Stateful multi-phase CREATE -> STOP -> DELETE with ID pool handoff & zero residue
    let phased_spec = json!({
        "schema": 1,
        "level": "L2",
        "target": {"service": "env-svc", "environment": "lab", "revision": "v2"},
        "load": {
            "iterations_per_second": 10,
            "duration_seconds": 2,
            "max_total_requests": 200,
            "max_concurrency": 16,
            "retries": 0,
            "redirects": 0,
            "drain_timeout_seconds": 15
        },
        "isolation": isolation,
        "scenarios": [{
            "name": "env_lifecycle",
            "phases": [
                {
                    "name": "create",
                    "iterations_per_second": 10,
                    "count": 6,
                    "export_pool": {"pool": "env_ids", "from_extract": "env_id"},
                    "steps": [{
                        "name": "create-env",
                        "method": "POST",
                        "path": "/envs",
                        "effect": "async",
                        "body": {"run": "{{run_id}}", "idx": "{{iter}}"},
                        "assertions": [
                            {"kind": "status", "equals": 202},
                            {"kind": "json_value", "path": "$.accepted", "equals": true}
                        ],
                        "extract": {"env_id": "$.env_id"},
                        "poll": {
                            "path": "/envs/{{extracted.env_id}}/status",
                            "interval_ms": 50,
                            "timeout_ms": 3000,
                            "status_path": "$.status",
                            "done_values": ["READY"],
                            "failed_values": ["FAILED"]
                        }
                    }]
                },
                {
                    "name": "stop",
                    "iterations_per_second": 10,
                    "from_pool": "env_ids",
                    "steps": [{
                        "name": "stop-env",
                        "method": "POST",
                        "path": "/envs/{{pool.env_ids}}/stop",
                        "effect": "async",
                        "assertions": [
                            {"kind": "status", "equals": 202},
                            {"kind": "json_value", "path": "$.action", "equals": "stop"}
                        ],
                        "poll": {
                            "path": "/envs/{{pool.env_ids}}/status",
                            "interval_ms": 50,
                            "timeout_ms": 3000,
                            "status_path": "$.status",
                            "done_values": ["STOPPED"],
                            "failed_values": ["FAILED"]
                        }
                    }]
                },
                {
                    "name": "delete",
                    "iterations_per_second": 10,
                    "from_pool": "env_ids",
                    "steps": [{
                        "name": "delete-env",
                        "method": "DELETE",
                        "path": "/envs/{{pool.env_ids}}",
                        "effect": "async",
                        "assertions": [
                            {"kind": "status", "equals": 202},
                            {"kind": "json_value", "path": "$.action", "equals": "delete"}
                        ],
                        "poll": {
                            "path": "/envs/{{pool.env_ids}}/status",
                            "interval_ms": 50,
                            "timeout_ms": 3000,
                            "status_path": "$.status",
                            "done_values": ["DELETED"],
                            "failed_values": ["FAILED"]
                        }
                    }]
                }
            ]
        }]
    });
    let phased_spec_path = tmp.path().join("phased-spec.json");
    write_json_file(&phased_spec_path, &phased_spec);
    let phased_plan_dir = tmp.path().join("phased-plan");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "plan",
            "--spec",
            phased_spec_path.to_str().unwrap(),
            "--out",
            phased_plan_dir.to_str().unwrap(),
        ]),
        0
    );
    let phased_run_dir = tmp.path().join("phased-run");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "run",
            "--plan",
            phased_plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "env_lifecycle",
            "--base-url",
            &format!("http://{addr}"),
            "--max-error-rate",
            "0.05",
            "--max-stale-seconds",
            "5",
            "--out",
            phased_run_dir.to_str().unwrap(),
        ]),
        0
    );
    let phased_exec = read_json_file(&phased_run_dir.join("execution.json"));
    assert_eq!(phased_exec["status"], "passed");
    assert_eq!(phased_exec["l2_lifecycle"]["residue_check"]["remaining"], 0);
    let by_ph = phased_exec["summary"]["by_phase"].as_array().unwrap();
    assert_eq!(by_ph.len(), 3);
    assert_eq!(by_ph[0]["name"], "create");
    assert_eq!(by_ph[0]["exported_count"], 6);
    assert_eq!(by_ph[1]["name"], "stop");
    assert_eq!(by_ph[1]["consumed_count"], 6);
    assert_eq!(by_ph[2]["name"], "delete");
    assert_eq!(by_ph[2]["consumed_count"], 6);
    assert_eq!(phased_exec["summary"]["l2_metrics"]["terminal_ok"], 18);
    assert_eq!(phased_exec["summary"]["l2_metrics"]["terminal_failed"], 0);
    {
        let g = state.lock().unwrap();
        assert_eq!(g.stopped_envs, 6);
        assert_eq!(g.deleted_envs, 6);
    }

    // Diagnose accepts stateful phased execution cleanly and preserves facts.by_phase
    let phased_diag_dir = tmp.path().join("phased-diag");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        phased_run_dir.join("execution.json").to_str().unwrap(),
        "--out",
        phased_diag_dir.to_str().unwrap(),
    ]);
    let phased_diag = read_json_file(&phased_diag_dir.join("diagnosis.json"));
    assert_eq!(
        phased_diag["facts"]["by_phase"].as_array().unwrap().len(),
        3
    );

    server_handle.abort();
}

#[test]
fn m2_3_discovery_capacity_curve_and_k8s_sizing_html_report_en_and_zh() {
    let tmp = TempDir::new("m2-3-disc-report");
    let discovery_doc = json!({
        "schema": 1,
        "kind": "discovery",
        "discovery_id": "abcd1234abcd1234abcd1234abcd1234",
        "level": "L2",
        "scenario": "mixed_rw",
        "target": {
            "service": "order-api",
            "environment": "staging",
            "revision": "v2.0"
        },
        "target_scope": "loopback",
        "status": "knee_detected",
        "stop_reason": "host_cpu_guard",
        "guards": {
            "max_error_rate": 0.01,
            "max_stale_seconds": 10.0,
            "max_host_cpu_ratio": 0.85,
            "max_pod_memory_ratio": 0.80
        },
        "sweet_spot": {
            "tier": 2,
            "target_rps": 140.0,
            "achieved_rps": 139.2,
            "p95_ms": 48.5,
            "health": "healthy"
        },
        "saturation_knee": {
            "tier": 3,
            "target_rps": 220.0,
            "achieved_rps": 198.0,
            "p95_ms": 142.0,
            "health": "breached",
            "knee_reason": "host_cpu_guard"
        },
        "tiers": [
            {
                "tier": 1,
                "target_rps": 60.0,
                "achieved_rps": 59.8,
                "error_rate": 0.0,
                "p50_ms": 16.0,
                "p95_ms": 28.0,
                "p99_ms": 41.0,
                "peak_host_cpu_ratio": 0.42,
                "peak_pod_memory_ratio": 0.45,
                "health": "healthy",
                "knee_reason": null
            },
            {
                "tier": 2,
                "target_rps": 140.0,
                "achieved_rps": 139.2,
                "error_rate": 0.0,
                "p50_ms": 24.0,
                "p95_ms": 48.5,
                "p99_ms": 72.0,
                "peak_host_cpu_ratio": 0.69,
                "peak_pod_memory_ratio": 0.56,
                "health": "healthy",
                "knee_reason": null
            },
            {
                "tier": 3,
                "target_rps": 220.0,
                "achieved_rps": 198.0,
                "error_rate": 0.002,
                "p50_ms": 62.0,
                "p95_ms": 142.0,
                "p99_ms": 210.0,
                "peak_host_cpu_ratio": 0.88,
                "peak_pod_memory_ratio": 0.65,
                "health": "breached",
                "knee_reason": "host_cpu_guard"
            }
        ],
        "sizing_basis": {
            "observed_replicas": 1,
            "limits_per_replica": {"cpu": 2.0, "memory": 2048.0},
            "sweet_spot_rps": 139.2,
            "peak_achieved_rps": 198.0,
            "single_replica_sweet_spot_rps": 139.2,
            "throughput_mapping": {
                "http_qps": 139.2,
                "business_tps": 69.6,
                "requests_per_iteration": 2.0,
                "level": "L2"
            },
            "observed_peaks": {
                "pod_cpu_cores": 1.35,
                "pod_memory_mib": 1146.0,
                "host_cpu_ratio": 0.88
            },
            "recommended_ha_baseline": {
                "replicas": 2,
                "cpu_request_cores": 1.0,
                "cpu_limit_cores": 2.0,
                "memory_request_mib": 1536,
                "memory_limit_mib": 2048,
                "estimated_cluster_sweet_spot_rps": 278.4
            },
            "recommended_hpa_peak": {
                "min_replicas": 2,
                "max_replicas": 4,
                "target_cpu_utilization_pct": 65,
                "estimated_peak_envelope_rps": 556.8
            },
            "mocked_dependencies": ["external-gateway"]
        }
    });
    let disc_path = tmp.path().join("discovery.json");
    write_json_file(&disc_path, &discovery_doc);

    // 1. EN report
    let en_dir = tmp.path().join("report-en");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "report",
            "--discovery",
            disc_path.to_str().unwrap(),
            "--out",
            en_dir.to_str().unwrap(),
        ]),
        0
    );
    let html_en = fs::read_to_string(en_dir.join("report.html")).unwrap();
    assert_safe_html(&html_en);
    assert!(
        !html_en
            .chars()
            .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
        "EN discovery report must contain zero Chinese characters"
    );
    assert!(html_en.contains("<svg"));
    assert!(html_en.contains("Sweet Spot"));
    assert!(html_en.contains("Saturation Knee"));
    assert!(html_en.contains("Daily HA Baseline"));
    assert!(html_en.contains("HPA Peak Envelope"));
    assert!(html_en.contains("139.2 QPS / 69.6 TPS"));
    assert!(html_en.contains("external-gateway"));

    // 2. ZH report
    let zh_dir = tmp.path().join("report-zh");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "zh",
            "report",
            "--discovery",
            disc_path.to_str().unwrap(),
            "--out",
            zh_dir.to_str().unwrap(),
        ]),
        0
    );
    let html_zh = fs::read_to_string(zh_dir.join("report.html")).unwrap();
    assert_safe_html(&html_zh);
    assert!(html_zh.contains("阶梯摸顶容量报告"));
    assert!(html_zh.contains("甜蜜点"));
    assert!(html_zh.contains("饱和拐点"));
    assert!(html_zh.contains("日常高可用基线"));
    assert!(html_zh.contains("高峰期弹性包络（HPA）"));
    assert!(html_zh.contains("边界披露"));

    // 3. Invalid flag combinations rejected
    let bad_dir = tmp.path().join("report-bad");
    assert_eq!(
        run_from_args(["lc", "report", "--out", bad_dir.to_str().unwrap()]),
        2
    );
}

#[test]
fn quick_read_only_probe_and_safety_gates_e2e() {
    let tmp = TempDir::new("quick-probe");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    let (addr, server_handle) = rt.block_on(spawn_server(move |req| async move {
        if req.uri().path() == "/products" {
            json_resp(StatusCode::OK, json!({"status": "ok", "items": [1, 2, 3]}))
        } else {
            json_resp(StatusCode::NOT_FOUND, json!({"error": "not_found"}))
        }
    }));

    // 1. Default zero-config GET quick probe passes and feeds cleanly into `lc diagnose`
    let q_dir = tmp.path().join("quick-default");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "--lang",
            "en",
            "quick",
            "--url",
            &format!("http://{addr}/products?page=1"),
            "--rate",
            "15",
            "--duration",
            "2",
            "--out",
            q_dir.to_str().unwrap(),
        ]),
        0
    );
    assert!(q_dir.join("plan.json").is_file());
    assert!(q_dir.join("metrics.json").is_file());
    let q_exec = read_json_file(&q_dir.join("execution.json"));
    assert_eq!(q_exec["status"], "passed");
    assert_eq!(q_exec["summary"]["actual_requests"], 30);
    assert_eq!(q_exec["summary"]["business_ok_requests"], 30);

    let diag_dir = tmp.path().join("quick-diag");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        q_dir.join("execution.json").to_str().unwrap(),
        "--out",
        diag_dir.to_str().unwrap(),
    ]);
    let diag = read_json_file(&diag_dir.join("diagnosis.json"));
    assert_eq!(diag["facts"]["business"]["ok_requests"], 30);

    // 2. Explicit --expect-contains passes on match and fails on mismatch
    let q_ok = tmp.path().join("quick-contains-ok");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "quick",
            "--url",
            &format!("http://{addr}/products"),
            "--rate",
            "10",
            "--duration",
            "1",
            "--expect-contains",
            "\"ok\"",
            "--out",
            q_ok.to_str().unwrap(),
        ]),
        0
    );
    let q_bad = tmp.path().join("quick-contains-bad");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "quick",
            "--url",
            &format!("http://{addr}/products"),
            "--rate",
            "10",
            "--duration",
            "1",
            "--expect-contains",
            "never-present-marker",
            "--out",
            q_bad.to_str().unwrap(),
        ]),
        4
    );

    // 3. Strictly read-only: POST rejected (exit 2)
    let q_post = tmp.path().join("quick-post");
    assert_eq!(
        run_from_args([
            "lc",
            "quick",
            "--url",
            &format!("http://{addr}/products"),
            "--method",
            "POST",
            "--out",
            q_post.to_str().unwrap(),
        ]),
        2
    );

    // 4. Remote host without --allow-remote-host rejected (exit 2), and prod alias rejected (exit 2)
    let q_rem_no = tmp.path().join("quick-rem-no");
    assert_eq!(
        run_from_args([
            "lc",
            "quick",
            "--url",
            "https://staging-api.example.internal/products",
            "--out",
            q_rem_no.to_str().unwrap(),
        ]),
        2
    );
    let q_rem_prod = tmp.path().join("quick-rem-prod");
    assert_eq!(
        run_from_args([
            "lc",
            "quick",
            "--url",
            "https://staging-api.example.internal/products",
            "--allow-remote-host",
            "staging-api.example.internal",
            "--environment",
            "prod",
            "--dry-run",
            "--out",
            q_rem_prod.to_str().unwrap(),
        ]),
        2
    );
    let q_rem_ok = tmp.path().join("quick-rem-ok");
    assert_eq!(
        run_from_args([
            "lc",
            "quick",
            "--url",
            "https://staging-api.example.internal/products",
            "--allow-remote-host",
            "staging-api.example.internal",
            "--environment",
            "staging",
            "--dry-run",
            "--out",
            q_rem_ok.to_str().unwrap(),
        ]),
        0
    );

    server_handle.abort();
}

#[test]
fn cache_and_mq_engine_diagnostics_detects_redis_kafka_rabbitmq_rocketmq_bottlenecks() {
    let tmp = TempDir::new("cache-mq-engine-diag");
    let base_dir = repo_root().join("examples/l1.4-synthetic");
    let exec_doc = read_json_file(&base_dir.join("execution.json"));
    let start_ts = exec_doc["window"]["started_unix"].as_i64().unwrap();

    // Target service with ample CPU/memory headroom
    let svc_doc = json!({
        "schema": 1,
        "level": "L0",
        "run": "aaaa1111111111111111111111111111",
        "source": "prometheus-live",
        "target": exec_doc["target"],
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 2048.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.2, 0.7, 0.8, 0.75, 0.7, 0.3, 0.2, 0.2]},
            "memory": {"values": [400.0, 480.0, 490.0, 485.0, 480.0, 470.0, 460.0, 460.0]}
        },
        "diagnostics": {
            "cpu_throttling_ratio": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            "restarts_total": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        }
    });
    let svc_path = tmp.path().join("svc.json");
    write_json_file(&svc_path, &svc_doc);

    // 1. Redis dependency with eviction storm + low hit ratio + high memory + blocked clients
    let redis_bad = json!({
        "schema": 1,
        "level": "L0",
        "run": "aaaa2222222222222222222222222222",
        "source": "prometheus-live",
        "target": {"service": "redis-cache", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 2.0, "memory": 1024.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.1, 0.8, 0.9, 0.85, 0.8, 0.2, 0.1, 0.1]},
            "memory": {"values": [400.0, 620.0, 640.0, 630.0, 625.0, 600.0, 590.0, 580.0]}
        },
        "diagnostics": {
            "cache_engine": {
                "engine": "redis",
                "hit_ratio": [0.95, 0.72, 0.58, 0.61, 0.65, 0.91, 0.94, 0.95],
                "evicted_keys_per_sec": [0.0, 12.5, 42.0, 35.0, 20.0, 0.0, 0.0, 0.0],
                "memory_used_ratio": [0.70, 0.88, 0.93, 0.91, 0.89, 0.74, 0.72, 0.70],
                "mem_fragmentation_ratio": [1.1, 1.3, 1.4, 1.35, 1.3, 1.15, 1.1, 1.1],
                "blocked_clients": [0.0, 2.0, 4.0, 3.0, 1.0, 0.0, 0.0, 0.0],
                "ops_per_sec": [50.0, 850.0, 1100.0, 980.0, 920.0, 80.0, 50.0, 50.0]
            }
        }
    });
    let redis_bad_path = tmp.path().join("dep-redis-bad.json");
    write_json_file(&redis_bad_path, &redis_bad);

    // 2. Kafka dependency with growing consumer lag + partition skew
    let kafka_bad = json!({
        "schema": 1,
        "level": "L0",
        "run": "aaaa3333333333333333333333333333",
        "source": "prometheus-live",
        "target": {"service": "orders-kafka", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 4096.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.2, 0.9, 1.0, 1.1, 1.0, 0.3, 0.2, 0.2]},
            "memory": {"values": [800.0, 1200.0, 1250.0, 1260.0, 1240.0, 1100.0, 1000.0, 950.0]}
        },
        "diagnostics": {
            "mq_engine": {
                "engine": "kafka",
                "consumer_lag": [50.0, 120.0, 680.0, 1340.0, 1890.0, 1750.0, 1600.0, 1500.0],
                "partition_skew_ratio": [1.1, 2.5, 4.5, 4.8, 4.2, 1.5, 1.2, 1.1],
                "broker_issues": [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                "message_rate": [10.0, 320.0, 410.0, 405.0, 390.0, 20.0, 10.0, 10.0]
            }
        }
    });
    let kafka_bad_path = tmp.path().join("dep-kafka-bad.json");
    write_json_file(&kafka_bad_path, &kafka_bad);

    let diag_dir = tmp.path().join("diag-cache-mq-en");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_path.to_str().unwrap(),
        "--dep-service",
        &format!("redis:cache={}", redis_bad_path.to_str().unwrap()),
        "--dep-service",
        &format!("kafka:mq={}", kafka_bad_path.to_str().unwrap()),
        "--out",
        diag_dir.to_str().unwrap(),
    ]);
    let diag = read_json_file(&diag_dir.join("diagnosis.json"));
    let hyps = diag["hypotheses"].as_array().unwrap();
    assert!(
        hyps.iter().any(|h| h["code"] == "CACHE_ENGINE_BOTTLENECK"),
        "expected CACHE_ENGINE_BOTTLENECK in {hyps:?}"
    );
    assert!(
        hyps.iter().any(|h| h["code"] == "MQ_ENGINE_BOTTLENECK"),
        "expected MQ_ENGINE_BOTTLENECK in {hyps:?}"
    );
    let levers = diag["tuning_recommendations"].as_array().unwrap();
    assert!(levers.iter().any(|l| l["category"] == "cache_engine"));
    assert!(levers.iter().any(|l| l["category"] == "mq_engine"));
    let layer6 = diag["layer_audit"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["layer"] == "app_runtime_and_dependencies")
        .unwrap();
    assert_eq!(layer6["status"], "suspect");

    let html_en =
        loadcompass::report::render_diagnosis_lang(&diag, None, loadcompass::i18n::Lang::En);
    assert_safe_html(&html_en);
    assert!(html_en.contains("Cache engine"));
    assert!(html_en.contains("MQ engine"));
    assert!(!html_en
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));

    let diag_zh_dir = tmp.path().join("diag-cache-mq-zh");
    let _ = run_from_args([
        "lc",
        "--lang",
        "zh",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_path.to_str().unwrap(),
        "--dep-service",
        &format!("redis:cache={}", redis_bad_path.to_str().unwrap()),
        "--dep-service",
        &format!("kafka:mq={}", kafka_bad_path.to_str().unwrap()),
        "--out",
        diag_zh_dir.to_str().unwrap(),
    ]);
    let diag_zh = read_json_file(&diag_zh_dir.join("diagnosis.json"));
    let html_zh =
        loadcompass::report::render_diagnosis_lang(&diag_zh, None, loadcompass::i18n::Lang::Zh);
    assert_safe_html(&html_zh);
    assert!(html_zh.contains("缓存引擎"));
    assert!(html_zh.contains("消息队列"));

    // 3. Healthy Redis + draining Kafka + mocked Redis must NOT trigger real engine bottlenecks
    let redis_ok = json!({
        "schema": 1,
        "level": "L0",
        "run": "aaaa4444444444444444444444444444",
        "source": "prometheus-live",
        "target": {"service": "redis-ok", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 2.0, "memory": 1024.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.1, 0.3, 0.35, 0.3, 0.25, 0.1, 0.1, 0.1]},
            "memory": {"values": [300.0, 320.0, 330.0, 325.0, 320.0, 310.0, 305.0, 300.0]}
        },
        "diagnostics": {
            "cache_engine": {
                "engine": "redis",
                "hit_ratio": [0.97, 0.96, 0.95, 0.96, 0.97, 0.97, 0.97, 0.97],
                "evicted_keys_per_sec": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                "memory_used_ratio": [0.30, 0.32, 0.33, 0.32, 0.31, 0.30, 0.30, 0.30],
                "blocked_clients": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                "ops_per_sec": [100.0, 900.0, 950.0, 920.0, 880.0, 120.0, 100.0, 100.0]
            }
        }
    });
    let redis_ok_path = tmp.path().join("dep-redis-ok.json");
    write_json_file(&redis_ok_path, &redis_ok);

    let kafka_draining = json!({
        "schema": 1,
        "level": "L0",
        "run": "aaaa5555555555555555555555555555",
        "source": "prometheus-live",
        "target": {"service": "kafka-ok", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 4096.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.1, 0.4, 0.4, 0.35, 0.3, 0.1, 0.1, 0.1]},
            "memory": {"values": [600.0, 620.0, 630.0, 620.0, 610.0, 600.0, 600.0, 600.0]}
        },
        "diagnostics": {
            "mq_engine": {
                "engine": "kafka",
                "consumer_lag": [2000.0, 1800.0, 1200.0, 600.0, 150.0, 50.0, 10.0, 0.0],
                "partition_skew_ratio": [1.2, 1.2, 1.1, 1.1, 1.0, 1.0, 1.0, 1.0],
                "broker_issues": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
            }
        }
    });
    let kafka_draining_path = tmp.path().join("dep-kafka-draining.json");
    write_json_file(&kafka_draining_path, &kafka_draining);

    let diag_ok_dir = tmp.path().join("diag-cache-mq-ok");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_path.to_str().unwrap(),
        "--dep-service",
        &format!("redis:cache={}", redis_ok_path.to_str().unwrap()),
        "--dep-service",
        &format!("kafka:mq={}", kafka_draining_path.to_str().unwrap()),
        "--dep-service",
        &format!("redis-stub:cache:mock={}", redis_bad_path.to_str().unwrap()),
        "--out",
        diag_ok_dir.to_str().unwrap(),
    ]);
    let diag_ok = read_json_file(&diag_ok_dir.join("diagnosis.json"));
    let ok_hyps = diag_ok["hypotheses"].as_array().unwrap();
    assert!(!ok_hyps
        .iter()
        .any(|h| h["code"] == "CACHE_ENGINE_BOTTLENECK"));
    assert!(!ok_hyps.iter().any(|h| h["code"] == "MQ_ENGINE_BOTTLENECK"));
}

#[test]
fn declarative_signal_profiles_support_es_gateway_custom_json_and_escape_html() {
    let tmp = TempDir::new("signal-profiles-e2e");
    let base_dir = repo_root().join("examples/l1.4-synthetic");
    let exec_doc = read_json_file(&base_dir.join("execution.json"));
    let start_ts = exec_doc["window"]["started_unix"].as_i64().unwrap();

    // 1. Repository example custom signal profile passes strict offline validation
    let example_prof = loadcompass::signal_profiles::load_signal_profile(
        &repo_root().join("examples/signal-profile.example.json"),
    )
    .expect("examples/signal-profile.example.json must validate");
    assert_eq!(example_prof.engine, "clickhouse");

    // 2. CLI `lc collect --signal-profile` rejects unscoped PromQL offline before any network call
    let bad_prof = tmp.path().join("bad-profile.json");
    write_json_file(
        &bad_prof,
        &json!({
            "schema": 1,
            "kind": "middleware",
            "engine": "unsafe-mw",
            "category": "custom",
            "signals": [{
                "name": "q",
                "label": "Queries",
                "unit": "count",
                "promql": "sum(unscoped_metric_total)"
            }]
        }),
    );
    let fake_kube = tmp.path().join("kube.yml");
    fs::write(&fake_kube, "apiVersion: v1\nkind: Config\n").unwrap();
    let bad_out = tmp.path().join("collect-bad-prof");
    assert_eq!(
        run_from_args([
            "lc",
            "collect",
            "--kubeconfig",
            fake_kube.to_str().unwrap(),
            "--environment",
            "staging",
            "--namespace",
            "app",
            "--minutes",
            "5",
            "--signal-profile",
            bad_prof.to_str().unwrap(),
            "--out",
            bad_out.to_str().unwrap(),
        ]),
        2
    );

    // 3. Target service with gateway bottleneck + ES & custom middleware bottlenecks (including XSS payload escaping check)
    let svc_doc = json!({
        "schema": 1,
        "level": "L0",
        "run": "bbbb1111111111111111111111111111",
        "source": "prometheus-live",
        "target": exec_doc["target"],
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 2048.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.2, 0.7, 0.75, 0.7, 0.65, 0.3, 0.2, 0.2]},
            "memory": {"values": [400.0, 460.0, 470.0, 465.0, 460.0, 450.0, 440.0, 440.0]}
        },
        "diagnostics": {
            "gateway_engines": [{
                "kind": "gateway",
                "engine": "envoy",
                "category": "gateway",
                "advice": "Raise max_pending_requests or relieve upstream.",
                "typical_knobs": "Envoy circuit_breakers",
                "signals": [{
                    "name": "upstream_overflow_per_sec",
                    "label": "Circuit-breaker overflow",
                    "unit": "/s",
                    "aggregation": "peak",
                    "threshold": {"op": "gte", "value": 1.0},
                    "values": [0.0, 4.0, 12.5, 9.0, 5.0, 0.0, 0.0, 0.0]
                }]
            }]
        }
    });
    let svc_path = tmp.path().join("svc-gw.json");
    write_json_file(&svc_path, &svc_doc);

    let es_dep = json!({
        "schema": 1,
        "level": "L0",
        "run": "bbbb2222222222222222222222222222",
        "source": "prometheus-live",
        "target": {"service": "search-es", "environment": "staging", "revision": "history"},
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 4096.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.2, 1.2, 1.4, 1.3, 1.1, 0.3, 0.2, 0.2]},
            "memory": {"values": [1200.0, 1600.0, 1650.0, 1620.0, 1600.0, 1500.0, 1450.0, 1400.0]}
        },
        "diagnostics": {
            "middleware_engines": [{
                "kind": "middleware",
                "engine": "elasticsearch",
                "category": "search",
                "advice": "Tune ES bulk/search queues.",
                "typical_knobs": "Shard count & heap",
                "signals": [
                    {
                        "name": "thread_pool_rejected_per_sec",
                        "label": "Rejected <script>x</script>",
                        "unit": "/s",
                        "aggregation": "peak",
                        "threshold": {"op": "gte", "value": 1.0},
                        "values": [0.0, 3.0, 9.5, 7.0, 4.0, 0.0, 0.0, 0.0]
                    },
                    {
                        "name": "jvm_heap_used_ratio",
                        "label": "JVM heap",
                        "unit": "ratio",
                        "aggregation": "peak",
                        "threshold": {"op": "gte", "value": 0.85},
                        "values": [0.60, 0.88, 0.92, 0.90, 0.87, 0.65, 0.62, 0.60]
                    }
                ]
            }]
        }
    });
    let es_path = tmp.path().join("dep-es.json");
    write_json_file(&es_path, &es_dep);

    let diag_dir = tmp.path().join("diag-sp");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_path.to_str().unwrap(),
        "--dep-service",
        &format!("es:search={}", es_path.to_str().unwrap()),
        "--out",
        diag_dir.to_str().unwrap(),
    ]);
    let diag = read_json_file(&diag_dir.join("diagnosis.json"));
    let hyps = diag["hypotheses"].as_array().unwrap();
    assert!(hyps
        .iter()
        .any(|h| h["code"] == "MIDDLEWARE_ENGINE_BOTTLENECK"));
    assert!(hyps
        .iter()
        .any(|h| h["code"] == "GATEWAY_ENGINE_BOTTLENECK"));
    let levers = diag["tuning_recommendations"].as_array().unwrap();
    assert!(levers.iter().any(|l| l["category"] == "middleware_engine"));
    assert!(levers
        .iter()
        .any(|l| l["category"] == "gateway_and_timeout"));

    let html_en =
        loadcompass::report::render_diagnosis_lang(&diag, None, loadcompass::i18n::Lang::En);
    assert_safe_html(&html_en);
    assert!(html_en.contains("elasticsearch"));
    assert!(!html_en.contains("<script>x</script>"));
    assert!(!html_en
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));

    let html_zh =
        loadcompass::report::render_diagnosis_lang(&diag, None, loadcompass::i18n::Lang::Zh);
    assert_safe_html(&html_zh);
    assert!(html_zh.contains("中间件引擎"));
}

#[test]
fn m3_2_multilanguage_runtime_profiles_classify_go_nodejs_rust_and_clear_jvm_blind_spot() {
    let tmp = TempDir::new("m3-2-runtime-signals");
    let base_dir = repo_root().join("examples/l1.4-synthetic");
    let exec_doc = read_json_file(&base_dir.join("execution.json"));
    let start_ts = exec_doc["window"]["started_unix"].as_i64().unwrap();

    // 1. Go service with GC stall + goroutine growth leak (and jvm_runtime=false)
    let go_bad = json!({
        "schema": 1,
        "level": "L0",
        "run": "cccc1111111111111111111111111111",
        "source": "prometheus-live",
        "target": exec_doc["target"],
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 2048.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.2, 1.2, 1.5, 1.4, 1.3, 0.3, 0.2, 0.2]},
            "memory": {"values": [300.0, 520.0, 580.0, 560.0, 540.0, 480.0, 460.0, 450.0]}
        },
        "diagnostics": {
            "capability_coverage": {
                "jvm_runtime": false,
                "http_app_metrics": true
            },
            "app_runtime": {
                "runtime_profiles": [{
                    "kind": "runtime",
                    "engine": "go",
                    "category": "runtime",
                    "advice": "Inspect Go GC pause and goroutine growth.",
                    "typical_knobs": "GOMAXPROCS, GOMEMLIMIT / GOGC",
                    "signals": [
                        {
                            "name": "go_gc_pause_ratio",
                            "label": "Go GC pause",
                            "unit": "ratio",
                            "aggregation": "peak",
                            "threshold": {"op": "gte", "value": 0.10},
                            "values": [0.01, 0.11, 0.18, 0.15, 0.12, 0.02, 0.01, 0.01]
                        },
                        {
                            "name": "go_goroutines_delta",
                            "label": "Goroutine growth",
                            "unit": "count",
                            "aggregation": "delta",
                            "threshold": {"op": "gte", "value": 500.0},
                            "values": [120.0, 200.0, 480.0, 760.0, 1050.0, 900.0, 820.0, 780.0]
                        }
                    ]
                }]
            }
        }
    });
    let go_bad_path = tmp.path().join("svc-go-bad.json");
    write_json_file(&go_bad_path, &go_bad);

    let diag_go_dir = tmp.path().join("diag-go-bad");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        go_bad_path.to_str().unwrap(),
        "--out",
        diag_go_dir.to_str().unwrap(),
    ]);
    let diag_go = read_json_file(&diag_go_dir.join("diagnosis.json"));
    let hyps = diag_go["hypotheses"].as_array().unwrap();
    assert!(
        hyps.iter().any(|h| h["code"] == "RUNTIME_BOTTLENECK"),
        "expected RUNTIME_BOTTLENECK in {hyps:?}"
    );
    let layer6 = diag_go["layer_audit"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["layer"] == "app_runtime_and_dependencies")
        .unwrap();
    assert_eq!(layer6["status"], "suspect");

    let html_en =
        loadcompass::report::render_diagnosis_lang(&diag_go, None, loadcompass::i18n::Lang::En);
    assert_safe_html(&html_en);
    assert!(html_en.contains("Runtime <code>go</code> saturation"));
    assert!(!html_en.contains("JVM Runtime Metrics"));
    assert!(!html_en
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));

    let html_zh =
        loadcompass::report::render_diagnosis_lang(&diag_go, None, loadcompass::i18n::Lang::Zh);
    assert_safe_html(&html_zh);
    assert!(html_zh.contains("运行时 <code>go</code> 饱和瓶颈"));

    // 2. Node.js event-loop lag + Rust Tokio queue saturation
    let node_rust_bad = json!({
        "schema": 1,
        "level": "L0",
        "run": "cccc2222222222222222222222222222",
        "source": "prometheus-live",
        "target": exec_doc["target"],
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 2048.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.2, 0.8, 0.9, 0.85, 0.8, 0.2, 0.2, 0.2]},
            "memory": {"values": [300.0, 420.0, 450.0, 440.0, 430.0, 400.0, 390.0, 390.0]}
        },
        "diagnostics": {
            "app_runtime": {
                "runtime_profiles": [
                    {
                        "kind": "runtime",
                        "engine": "nodejs",
                        "category": "runtime",
                        "advice": "Offload blocking main-thread work.",
                        "typical_knobs": "Worker Threads",
                        "signals": [{
                            "name": "eventloop_lag_p99_ms",
                            "label": "Event-loop lag P99",
                            "unit": "ms",
                            "aggregation": "peak",
                            "threshold": {"op": "gte", "value": 50.0},
                            "values": [2.0, 45.0, 128.0, 110.0, 82.0, 4.0, 2.0, 2.0]
                        }]
                    },
                    {
                        "kind": "runtime",
                        "engine": "rust-tokio",
                        "category": "runtime",
                        "advice": "Move sync work to spawn_blocking.",
                        "typical_knobs": "TOKIO_WORKER_THREADS",
                        "signals": [{
                            "name": "tokio_global_queue_depth",
                            "label": "Tokio global queue",
                            "unit": "count",
                            "aggregation": "peak",
                            "threshold": {"op": "gte", "value": 64.0},
                            "values": [0.0, 40.0, 128.0, 96.0, 72.0, 0.0, 0.0, 0.0]
                        }]
                    }
                ]
            }
        }
    });
    let node_rust_path = tmp.path().join("svc-node-rust.json");
    write_json_file(&node_rust_path, &node_rust_bad);
    let diag_nr_dir = tmp.path().join("diag-node-rust");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        node_rust_path.to_str().unwrap(),
        "--out",
        diag_nr_dir.to_str().unwrap(),
    ]);
    let diag_nr = read_json_file(&diag_nr_dir.join("diagnosis.json"));
    let nr_hyp = diag_nr["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["code"] == "RUNTIME_BOTTLENECK")
        .expect("expected RUNTIME_BOTTLENECK for nodejs/rust-tokio");
    let nr_ev = nr_hyp["supporting_evidence"].to_string();
    assert!(nr_ev.contains("nodejs"));
    assert!(nr_ev.contains("rust-tokio"));

    // 3. Healthy Go service does NOT emit RUNTIME_BOTTLENECK and clears JVM blind spot
    let go_ok = json!({
        "schema": 1,
        "level": "L0",
        "run": "cccc3333333333333333333333333333",
        "source": "prometheus-live",
        "target": exec_doc["target"],
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 4.0, "memory": 2048.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.2, 0.5, 0.55, 0.5, 0.48, 0.2, 0.2, 0.2]},
            "memory": {"values": [200.0, 240.0, 250.0, 245.0, 240.0, 220.0, 210.0, 200.0]}
        },
        "diagnostics": {
            "capability_coverage": {
                "jvm_runtime": false,
                "http_app_metrics": true
            },
            "app_runtime": {
                "runtime_profiles": [{
                    "kind": "runtime",
                    "engine": "go",
                    "category": "runtime",
                    "advice": "",
                    "typical_knobs": "",
                    "signals": [{
                        "name": "go_gc_pause_ratio",
                        "label": "Go GC pause",
                        "unit": "ratio",
                        "aggregation": "peak",
                        "threshold": {"op": "gte", "value": 0.10},
                        "values": [0.005, 0.01, 0.012, 0.011, 0.01, 0.006, 0.005, 0.005]
                    }]
                }]
            }
        }
    });
    let go_ok_path = tmp.path().join("svc-go-ok.json");
    write_json_file(&go_ok_path, &go_ok);
    let diag_go_ok_dir = tmp.path().join("diag-go-ok");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        go_ok_path.to_str().unwrap(),
        "--out",
        diag_go_ok_dir.to_str().unwrap(),
    ]);
    let diag_go_ok = read_json_file(&diag_go_ok_dir.join("diagnosis.json"));
    assert!(!diag_go_ok["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["code"] == "RUNTIME_BOTTLENECK"));
    let html_go_ok =
        loadcompass::report::render_diagnosis_lang(&diag_go_ok, None, loadcompass::i18n::Lang::En);
    assert_safe_html(&html_go_ok);
    assert!(html_go_ok.contains("Runtime <code>go</code> healthy"));
    assert!(!html_go_ok.contains("JVM Runtime Metrics"));
}

#[test]
fn m3_3_native_http2_and_grpc_load_preserves_multiplexing_timing_and_traceparent() {
    use http::{HeaderMap, HeaderValue};
    use http_body_util::BodyExt;
    use hyper::body::{Bytes, Frame, Incoming};
    use hyper::server::conn::http2;
    use hyper::service::service_fn;
    use hyper::{Request, Response, StatusCode, Version};
    use hyper_util::rt::{TokioExecutor, TokioIo};
    use std::convert::Infallible;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    // Tiny zero-dependency hyper::body::Body yielding data + trailers frames
    struct FrameBody(std::collections::VecDeque<Result<Frame<Bytes>, Infallible>>);
    impl hyper::body::Body for FrameBody {
        type Data = Bytes;
        type Error = Infallible;
        fn poll_frame(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
            std::task::Poll::Ready(self.0.pop_front())
        }
    }
    fn frame_body(items: Vec<Result<Frame<Bytes>, Infallible>>) -> FrameBody {
        FrameBody(items.into())
    }

    let tmp = TempDir::new("m3-3-h2-grpc");
    let rt = tokio::runtime::Runtime::new().unwrap();

    // 1. Spin up a real loopback HTTP/2 (h2c) server that serves both plain HTTP/2 and gRPC unary RPCs with HTTP/2 TRAILERS
    let conn_count = Arc::new(AtomicUsize::new(0));
    let traceparent_seen = Arc::new(AtomicUsize::new(0));
    let grpc_raw_seen = Arc::new(AtomicUsize::new(0));
    let grpc_json_seen = Arc::new(AtomicUsize::new(0));

    let (addr, server_handle) = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let cc = conn_count.clone();
        let tp = traceparent_seen.clone();
        let gr = grpc_raw_seen.clone();
        let gj = grpc_json_seen.clone();

        let handle = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                cc.fetch_add(1, Ordering::Relaxed);
                let tp = tp.clone();
                let gr = gr.clone();
                let gj = gj.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let tp = tp.clone();
                        let gr = gr.clone();
                        let gj = gj.clone();
                        async move {
                            assert_eq!(req.version(), Version::HTTP_2);
                            if let Some(hdr) = req.headers().get("traceparent") {
                                if hdr.to_str().unwrap_or("").starts_with("00-") {
                                    tp.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                            let path = req.uri().path().to_string();
                            let ct = req
                                .headers()
                                .get("content-type")
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or("")
                                .to_string();
                            let body_bytes = req
                                .into_body()
                                .collect()
                                .await
                                .map(|c| c.to_bytes().to_vec())
                                .unwrap_or_default();

                            if path == "/api/h2/items" {
                                let payload =
                                    Bytes::from_static(br#"{"items":[{"id":1}],"proto":"h2"}"#);
                                return Ok::<_, Infallible>(
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(frame_body(vec![Ok(Frame::data(payload))]))
                                        .unwrap(),
                                );
                            }

                            if path == "/orders.v1.OrderService/GetOrder" {
                                let decoded = loadcompass::grpc::decode_grpc_frame(&body_bytes)
                                    .expect("valid incoming gRPC 5-byte frame");
                                let reply_payload = if ct.contains("grpc+json") {
                                    gj.fetch_add(1, Ordering::Relaxed);
                                    let _: Value = serde_json::from_slice(&decoded)
                                        .expect("valid JSON inside grpc+json frame");
                                    br#"{"order_id":"ord-1","status":"READY"}"#.to_vec()
                                } else {
                                    gr.fetch_add(1, Ordering::Relaxed);
                                    assert_eq!(decoded, b"\x08\x2a");
                                    b"\x08\x2a\x12\x02ok".to_vec()
                                };
                                let framed =
                                    loadcompass::grpc::encode_grpc_frame(&reply_payload).unwrap();
                                let mut trailers = HeaderMap::new();
                                trailers.insert("grpc-status", HeaderValue::from_static("0"));
                                trailers.insert("grpc-message", HeaderValue::from_static("OK"));
                                return Ok(Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-type", ct)
                                    .body(frame_body(vec![
                                        Ok(Frame::data(Bytes::from(framed))),
                                        Ok(Frame::trailers(trailers)),
                                    ]))
                                    .unwrap());
                            }

                            if path == "/orders.v1.OrderService/FailRpc" {
                                let mut trailers = HeaderMap::new();
                                trailers.insert("grpc-status", HeaderValue::from_static("13"));
                                trailers.insert(
                                    "grpc-message",
                                    HeaderValue::from_static("internal error"),
                                );
                                return Ok(Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-type", "application/grpc")
                                    .body(frame_body(vec![Ok(Frame::trailers(trailers))]))
                                    .unwrap());
                            }

                            Ok(Response::builder()
                                .status(StatusCode::NOT_FOUND)
                                .body(frame_body(vec![Ok(Frame::data(Bytes::from_static(
                                    b"not found",
                                )))]))
                                .unwrap())
                        }
                    });
                    let _ = http2::Builder::new(TokioExecutor::new())
                        .serve_connection(io, svc)
                        .await;
                });
            }
        });
        (addr, handle)
    });

    let base_url = format!("http://{addr}");

    // 2. Plan & run HTTP/2 scenario (multiplexed)
    let h2_spec = tmp.path().join("h2-spec.json");
    write_json_file(
        &h2_spec,
        &json!({
            "schema": 1,
            "level": "L1",
            "target": {"service": "h2-api", "environment": "lab", "revision": "v1"},
            "load": {"iterations_per_second": 10, "duration_seconds": 2, "max_total_requests": 50, "max_concurrency": 8},
            "scenarios": [{
                "name": "h2_read",
                "protocol": "http2",
                "steps": [{
                    "name": "list_items",
                    "method": "GET",
                    "path": "/api/h2/items",
                    "effect": "read",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "json_value", "path": "$.proto", "equals": "h2"}
                    ]
                }]
            }]
        }),
    );
    let h2_plan_dir = tmp.path().join("h2-plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            h2_spec.to_str().unwrap(),
            "--out",
            h2_plan_dir.to_str().unwrap(),
        ]),
        0
    );
    let h2_run_dir = tmp.path().join("h2-run");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "run",
            "--plan",
            h2_plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "h2_read",
            "--base-url",
            &base_url,
            "--out",
            h2_run_dir.to_str().unwrap(),
        ]),
        0
    );
    let h2_exec = read_json_file(&h2_run_dir.join("execution.json"));
    let h2_reqs = h2_exec["summary"]["actual_requests"].as_u64().unwrap();
    assert!(
        h2_reqs >= 10,
        "expected >=10 HTTP/2 requests, got {h2_reqs}"
    );
    assert_eq!(h2_exec["summary"]["business_failed_requests"], 0);
    assert_eq!(h2_exec["summary"]["business_ok_requests"], h2_reqs);
    assert!(h2_exec["summary"]["timing_breakdown_ms"]["waiting"]["p95"]
        .as_f64()
        .is_some());
    assert!(
        conn_count.load(Ordering::Relaxed) <= 4,
        "HTTP/2 should multiplex requests over very few TCP connections"
    );
    assert!(traceparent_seen.load(Ordering::Relaxed) >= h2_reqs as usize);

    // 3. Plan & run gRPC L1 read scenario (both raw base64 Protobuf and application/grpc+json)
    let raw_proto_b64 = loadcompass::grpc::encode_base64(b"\x08\x2a");
    let grpc_spec = tmp.path().join("grpc-spec.json");
    write_json_file(
        &grpc_spec,
        &json!({
            "schema": 1,
            "level": "L1",
            "target": {"service": "orders-grpc", "environment": "lab", "revision": "v1"},
            "load": {"iterations_per_second": 5, "duration_seconds": 2, "max_total_requests": 50, "max_concurrency": 4},
            "scenarios": [{
                "name": "grpc_read",
                "protocol": "grpc",
                "steps": [
                    {
                        "name": "get_order_proto",
                        "method": "POST",
                        "path": "/orders.v1.OrderService/GetOrder",
                        "effect": "read",
                        "body_base64": raw_proto_b64,
                        "assertions": [
                            {"kind": "status", "equals": 200},
                            {"kind": "grpc_status", "equals": 0},
                            {"kind": "body_non_empty", "equals": true}
                        ]
                    },
                    {
                        "name": "get_order_json",
                        "method": "POST",
                        "path": "/orders.v1.OrderService/GetOrder",
                        "effect": "read",
                        "body": {"order_id": "ord-1"},
                        "assertions": [
                            {"kind": "status", "equals": 200},
                            {"kind": "grpc_status", "equals": 0},
                            {"kind": "json_value", "path": "$.status", "equals": "READY"}
                        ]
                    }
                ]
            }]
        }),
    );
    let grpc_plan_dir = tmp.path().join("grpc-plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            grpc_spec.to_str().unwrap(),
            "--out",
            grpc_plan_dir.to_str().unwrap(),
        ]),
        0
    );
    let grpc_run_dir = tmp.path().join("grpc-run");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "run",
            "--plan",
            grpc_plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "grpc_read",
            "--base-url",
            &base_url,
            "--out",
            grpc_run_dir.to_str().unwrap(),
        ]),
        0
    );
    let grpc_exec = read_json_file(&grpc_run_dir.join("execution.json"));
    assert_eq!(grpc_exec["summary"]["business_failed_requests"], 0);
    assert!(
        grpc_exec["summary"]["business_ok_requests"]
            .as_u64()
            .unwrap()
            >= 10
    );
    assert!(grpc_raw_seen.load(Ordering::Relaxed) >= 5);
    assert!(grpc_json_seen.load(Ordering::Relaxed) >= 5);

    // 4. Non-zero gRPC status (grpc-status: 13 in trailers despite HTTP 200) fails business assertion
    let fail_resp = rt.block_on(loadcompass::engine::send_timed_http_protocol(
        "grpc",
        "POST",
        &format!("{base_url}/orders.v1.OrderService/FailRpc"),
        &[("content-type".into(), "application/grpc".into())],
        Some(loadcompass::grpc::encode_grpc_frame(&[]).unwrap()),
        std::time::Duration::from_secs(5),
        None,
    ));
    assert_eq!(fail_resp.status, Some(200));
    assert_eq!(fail_resp.grpc_status, Some(13));
    assert_eq!(fail_resp.grpc_message.as_deref(), Some("internal error"));

    // 5. L1 safety gates still block gRPC writes (effect != read) and invalid gRPC paths
    let grpc_write_spec = tmp.path().join("grpc-write-l1.json");
    write_json_file(
        &grpc_write_spec,
        &json!({
            "schema": 1,
            "level": "L1",
            "target": {"service": "orders-grpc", "environment": "lab", "revision": "v1"},
            "load": {"iterations_per_second": 5, "duration_seconds": 2, "max_total_requests": 20},
            "scenarios": [{
                "name": "bad_write",
                "protocol": "grpc",
                "steps": [{
                    "name": "create_order",
                    "method": "POST",
                    "path": "/orders.v1.OrderService/CreateOrder",
                    "effect": "write",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "grpc_status", "equals": 0}
                    ]
                }]
            }]
        }),
    );
    let grpc_write_plan = tmp.path().join("grpc-write-plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            grpc_write_spec.to_str().unwrap(),
            "--out",
            grpc_write_plan.to_str().unwrap(),
        ]),
        3
    );

    server_handle.abort();
}

#[test]
fn m3_4_cpu_profile_summary_attaches_hot_functions_when_app_cpu_dominates() {
    let tmp = TempDir::new("m3-4-cpu-profile");
    let base_dir = repo_root().join("examples/l1.4-synthetic");
    let exec_doc = read_json_file(&base_dir.join("execution.json"));
    let start_ts = exec_doc["window"]["started_unix"].as_i64().unwrap();

    // 1. Offline `lc profile --input <folded.txt>` parses folded stacks into normalized profile.json
    let folded_path = tmp.path().join("app.folded");
    fs::write(
        &folded_path,
        "main;handle_order;myapp::json::encode_big_payload 480\n\
         main;handle_order;regex::Regex::is_match 220\n\
         main;handle_order;misc_work<script>bad</script> 300\n",
    )
    .unwrap();
    let prof_out = tmp.path().join("prof-out");
    assert_eq!(
        run_from_args([
            "lc",
            "profile",
            "--input",
            folded_path.to_str().unwrap(),
            "--top",
            "5",
            "--out",
            prof_out.to_str().unwrap(),
        ]),
        0
    );
    let prof_doc = read_json_file(&prof_out.join("profile.json"));
    assert_eq!(prof_doc["source"], "folded");
    assert_eq!(prof_doc["total_samples"], 1000);
    assert_eq!(
        prof_doc["top_functions"][0]["function"],
        "myapp::json::encode_big_payload"
    );

    // 2. Service with pure app CPU saturation (94% of limit) + attached profile.json triggers CPU_PROFILE_HOTSPOT
    let cpu_sat_svc = json!({
        "schema": 1,
        "level": "L0",
        "run": "dddd1111111111111111111111111111",
        "source": "prometheus-live",
        "target": exec_doc["target"],
        "range": {"start": start_ts - 10, "end": start_ts + 60, "step_seconds": 10},
        "units": {"cpu": "cores", "memory": "MiB"},
        "limits_per_replica": {"cpu": 2.0, "memory": 2048.0},
        "replicas": [{"id": "P01"}],
        "service": {
            "cpu": {"values": [0.2, 1.75, 1.92, 1.88, 1.85, 0.3, 0.2, 0.2]},
            "memory": {"values": [400.0, 520.0, 540.0, 530.0, 525.0, 480.0, 460.0, 450.0]}
        },
        "diagnostics": {
            "cpu_throttling_ratio": [0.0, 0.15, 0.28, 0.25, 0.20, 0.0, 0.0, 0.0]
        }
    });
    let svc_path = tmp.path().join("svc-cpu-sat.json");
    write_json_file(&svc_path, &cpu_sat_svc);

    let diag_dir = tmp.path().join("diag-prof");
    let _ = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        base_dir.join("execution.json").to_str().unwrap(),
        "--service",
        svc_path.to_str().unwrap(),
        "--profile",
        prof_out.join("profile.json").to_str().unwrap(),
        "--out",
        diag_dir.to_str().unwrap(),
    ]);
    let diag = read_json_file(&diag_dir.join("diagnosis.json"));
    let prof_hyp = diag["hypotheses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["code"] == "CPU_PROFILE_HOTSPOT")
        .expect("expected CPU_PROFILE_HOTSPOT hypothesis");
    assert!(prof_hyp["summary"]
        .as_str()
        .unwrap()
        .contains("myapp::json::encode_big_payload"));

    let html_en =
        loadcompass::report::render_diagnosis_lang(&diag, None, loadcompass::i18n::Lang::En);
    assert_safe_html(&html_en);
    assert!(html_en.contains("myapp::json::encode_big_payload"));
    assert!(!html_en.contains("<script>bad</script>"));
    assert!(!html_en
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));

    let html_zh =
        loadcompass::report::render_diagnosis_lang(&diag, None, loadcompass::i18n::Lang::Zh);
    assert_safe_html(&html_zh);
    assert!(html_zh.contains("CPU 剖析"));
}

#[test]
fn m4_1_multi_replica_scaling_linearity_audit_flags_sublinear_and_contention() {
    let tmp = TempDir::new("m4-1-scaling-audit");
    let syn_dir = repo_root().join("examples/l1.5-synthetic");
    let base_orig = read_json_file(&syn_dir.join("baseline-diagnosis.json"));

    let make_diag = |replicas: i64,
                     rps: f64,
                     p95: f64,
                     biz_ok: f64,
                     cpu_peak: f64,
                     db_lock_ms: f64,
                     rev: &str| {
        let mut d = base_orig.clone();
        d["target"]["revision"] = json!(rev);
        d["facts"]["planned"]["iterations_per_second"] = json!(rps as i64);
        d["facts"]["arrival"]["steady_rps"] = json!(rps);
        d["facts"]["business"]["steady_ok_rps"] = json!(rps * biz_ok);
        d["facts"]["business"]["request_success_rate"] = json!(biz_ok);
        d["facts"]["latency_ms"]["p95"] = json!(p95);
        d["facts"]["service"]["replica_count"] = json!(replicas);
        d["facts"]["service"]["metrics"]["cpu"]["total_limit"] = json!(2.0 * replicas as f64);
        d["facts"]["service"]["metrics"]["cpu"]["peak"] = json!(cpu_peak);
        d["facts"]["service"]["metrics"]["memory"]["total_limit"] = json!(1024.0 * replicas as f64);
        d["facts"]["dependencies"] = json!({
            "status": "observed",
            "items": [{
                "name": "mysql",
                "kind": "db",
                "mode": "real",
                "metrics": {
                    "db_engine": {
                        "engine": "mysql",
                        "lock_wait_ms_per_sec_peak": db_lock_ms,
                        "deadlocks_per_sec_peak": 0.0
                    }
                }
            }]
        });
        d
    };

    // 1. Baseline 1 replica (50 RPS, 40ms P95, 1.0 core) vs Linear 2 replicas (96 RPS, 42ms P95, 1.95 cores)
    let d1 = tmp.path().join("rep1.json");
    let d2_lin = tmp.path().join("rep2-linear.json");
    write_json_file(&d1, &make_diag(1, 50.0, 40.0, 1.0, 1.0, 15.0, "v2.1.0"));
    write_json_file(
        &d2_lin,
        &make_diag(2, 96.0, 42.0, 1.0, 1.95, 22.0, "v2.1.0"),
    );

    let out_lin = tmp.path().join("cmp-linear");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "compare",
            "--baseline",
            d1.to_str().unwrap(),
            "--candidate",
            d2_lin.to_str().unwrap(),
            "--mode",
            "scaling",
            "--allow-unverified-scale",
            "--out",
            out_lin.to_str().unwrap(),
        ]),
        0
    );
    let cmp_lin = read_json_file(&out_lin.join("comparison.json"));
    assert_eq!(cmp_lin["verdict"], "scaling_linear");
    assert_eq!(cmp_lin["scaling_audit"]["classification"], "linear");
    assert!(
        cmp_lin["scaling_audit"]["scaling_efficiency"]
            .as_f64()
            .unwrap()
            >= 0.90
    );
    let html_lin = fs::read_to_string(out_lin.join("report.html")).unwrap();
    assert_safe_html(&html_lin);
    assert!(html_lin.contains("Multi-Replica Scaling Linearity"));
    assert!(!html_lin
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)));

    // 2. Sub-linear 2 replicas with shared DB lock contention, tail latency amplification, and optimistic lock errors
    let d2_bad = tmp.path().join("rep2-sublinear.json");
    write_json_file(
        &d2_bad,
        &make_diag(2, 68.0, 115.0, 0.94, 2.2, 420.0, "v2.1.0"),
    );
    let out_bad = tmp.path().join("cmp-sublinear-zh");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "zh",
            "compare",
            "--baseline",
            d1.to_str().unwrap(),
            "--candidate",
            d2_bad.to_str().unwrap(),
            "--mode",
            "scaling",
            "--allow-unverified-scale",
            "--out",
            out_bad.to_str().unwrap(),
        ]),
        3
    );
    let cmp_bad = read_json_file(&out_bad.join("comparison.json"));
    assert_eq!(cmp_bad["verdict"], "scaling_sublinear");
    let sigs = cmp_bad["scaling_audit"]["contention_signals"]
        .as_array()
        .unwrap();
    assert!(sigs.iter().any(|s| s["code"] == "SUBLINEAR_THROUGHPUT"));
    assert!(sigs
        .iter()
        .any(|s| s["code"] == "TAIL_LATENCY_AMPLIFICATION"));
    assert!(sigs
        .iter()
        .any(|s| s["code"] == "CONFLICT_OR_ERROR_AMPLIFICATION"));
    assert!(sigs.iter().any(|s| s["code"] == "DB_LOCK_AMPLIFICATION"));
    let html_bad = fs::read_to_string(out_bad.join("report.html")).unwrap();
    assert_safe_html(&html_bad);
    assert!(html_bad.contains("多副本水平扩展线性度"));

    // 3. Revision mismatch is rejected in scaling mode (cannot mix code change with replica scaling)
    let d2_diff_rev = tmp.path().join("rep2-diff-rev.json");
    write_json_file(
        &d2_diff_rev,
        &make_diag(2, 96.0, 40.0, 1.0, 1.9, 20.0, "v2.2.0"),
    );
    let out_nc = tmp.path().join("cmp-diff-rev");
    assert_eq!(
        run_from_args([
            "lc",
            "compare",
            "--baseline",
            d1.to_str().unwrap(),
            "--candidate",
            d2_diff_rev.to_str().unwrap(),
            "--mode",
            "scaling",
            "--allow-unverified-scale",
            "--out",
            out_nc.to_str().unwrap(),
        ]),
        3
    );
    let cmp_nc = read_json_file(&out_nc.join("comparison.json"));
    assert_eq!(cmp_nc["verdict"], "not_comparable");
}

#[test]
fn m4_2_mcp_stdio_server_exercises_observe_plan_diagnose_compare() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let tmp = TempDir::new("m4-2-mcp-stdio");
    let root = repo_root();

    // Prepare a synthetic L0 export directory for `lc_observe`
    let obs_data = tmp.path().join("obs-data");
    fs::create_dir_all(&obs_data).unwrap();
    write_json_file(
        &obs_data.join("metrics.json"),
        &json!({
            "kind": "PodMetricsList",
            "apiVersion": "metrics.k8s.io/v1beta1",
            "items": [
                {
                    "metadata": {"name": "catalog-a", "namespace": "example"},
                    "timestamp": "2026-01-01T00:00:00Z",
                    "window": "30s",
                    "containers": [
                        {"name": "api", "usage": {"cpu": "250m", "memory": "256Mi"}}
                    ]
                }
            ]
        }),
    );

    let obs_out = tmp.path().join("out-observe");
    let plan_out = tmp.path().join("out-plan");
    let diag_out = tmp.path().join("out-diagnose");
    let rep_out = tmp.path().join("out-report");
    let cmp_out = tmp.path().join("out-compare");
    let prof_in = tmp.path().join("sample.folded");
    let prof_out = tmp.path().join("out-profile");
    fs::write(&prof_in, "main;json_parse 70\nmain;hash_body 30\n").unwrap();

    let requests = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}}),
        // Notification (no id) must not emit a response
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "lc_observe",
                "arguments": {
                    "config": root.join("examples/loadcompass.example.json"),
                    "data": obs_data,
                    "out": obs_out,
                    "lang": "en"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "lc_plan",
                "arguments": {
                    "spec": root.join("examples/l1-weighted-mix.example.json"),
                    "out": plan_out
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "lc_diagnose",
                "arguments": {
                    "execution": root.join("examples/l1.4-synthetic/execution.json"),
                    "service": root.join("examples/l1.4-synthetic/service-summary.json"),
                    "dependencies": root.join("examples/l1.4-synthetic/dependencies.json"),
                    "criteria": root.join("examples/l1.4-synthetic/criteria.json"),
                    "profile": prof_in,
                    "out": diag_out
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "lc_report",
                "arguments": {
                    "diagnosis": diag_out.join("diagnosis.json"),
                    "metrics": root.join("examples/l1.4-synthetic/metrics.json"),
                    "out": rep_out
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "lc_compare",
                "arguments": {
                    "baseline": root.join("examples/l1.5-synthetic/baseline-diagnosis.json"),
                    "candidate": root.join("examples/l1.5-synthetic/candidate-diagnosis.json"),
                    "baseline_meta": root.join("examples/l1.5-synthetic/baseline-meta.json"),
                    "candidate_meta": root.join("examples/l1.5-synthetic/candidate-meta.json"),
                    "criteria": root.join("examples/l1.5-synthetic/regression-criteria.json"),
                    "out": cmp_out
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "lc_profile",
                "arguments": {
                    "input": prof_in,
                    "top": 5,
                    "out": prof_out
                }
            }
        }),
        // Reject existing output directory cleanly (`isError: true`)
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "lc_plan",
                "arguments": {
                    "spec": root.join("examples/l1-weighted-mix.example.json"),
                    "out": plan_out
                }
            }
        }),
        // Unknown tool rejected cleanly (`isError: true`)
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "lc_run",
                "arguments": {}
            }
        }),
    ];

    let mut child = Command::new(env!("CARGO_BIN_EXE_lc"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn lc mcp");

    {
        let stdin = child.stdin.as_mut().expect("mcp stdin");
        for req in &requests {
            writeln!(stdin, "{}", serde_json::to_string(req).unwrap()).unwrap();
        }
        stdin.flush().unwrap();
    }
    let output = child.wait_with_output().expect("wait lc mcp");
    assert!(
        output.status.success(),
        "lc mcp exited non-zero: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout_str = String::from_utf8(output.stdout).unwrap();
    let responses: Vec<Value> = stdout_str
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid JSON-RPC line"))
        .collect();
    // 11 messages sent, 1 notification -> 10 responses
    assert_eq!(responses.len(), 10);

    // id 1: initialize
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "load-compass");

    // id 2: tools/list (offline/read-only only; never exposes remote load generators)
    let tools = responses[1]["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "lc_demo",
        "lc_observe",
        "lc_plan",
        "lc_diagnose",
        "lc_report",
        "lc_compare",
        "lc_profile",
    ] {
        assert!(names.contains(&expected), "missing MCP tool {expected}");
    }
    assert!(!names.contains(&"lc_run"));
    assert!(!names.contains(&"lc_discover"));

    // id 3: lc_observe
    assert_eq!(responses[2]["result"]["isError"], false);
    assert!(obs_out.join("summary.json").is_file());
    assert!(obs_out.join("report.html").is_file());

    // id 4: lc_plan
    assert_eq!(responses[3]["result"]["isError"], false);
    let plan_payload: Value = serde_json::from_str(
        responses[3]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(plan_payload["status"], "ready");
    assert!(plan_out.join("plan.json").is_file());

    // id 5: lc_diagnose
    assert_eq!(responses[4]["result"]["isError"], false);
    assert!(diag_out.join("diagnosis.json").is_file());
    let diag_doc = read_json_file(&diag_out.join("diagnosis.json"));
    assert!(!diag_doc["facts"]["profile"]["top_functions"]
        .as_array()
        .unwrap()
        .is_empty());

    // id 6: lc_report
    assert_eq!(responses[5]["result"]["isError"], false);
    let rep_html = fs::read_to_string(rep_out.join("report.html")).unwrap();
    assert_safe_html(&rep_html);

    // id 7: lc_compare
    assert_eq!(responses[6]["result"]["isError"], false);
    assert!(cmp_out.join("comparison.json").is_file());
    assert!(cmp_out.join("comparison.md").is_file());

    // id 8: lc_profile
    assert_eq!(responses[7]["result"]["isError"], false);
    assert!(prof_out.join("profile.json").is_file());

    // id 9: existing out dir rejected
    assert_eq!(responses[8]["result"]["isError"], true);
    assert!(responses[8]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("already exists"));

    // id 10: unknown/disallowed tool rejected
    assert_eq!(responses[9]["result"]["isError"], true);
    assert!(responses[9]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("unknown tool"));
}

#[test]
fn m4_3_ci_regression_gate_templates_and_nonzero_regression_exit() {
    let root = repo_root();
    let gh_tpl = fs::read_to_string(root.join("examples/ci/github-actions-regression.yml"))
        .expect("GitHub Actions regression template must exist");
    let gl_tpl = fs::read_to_string(root.join("examples/ci/gitlab-ci-regression.yml"))
        .expect("GitLab CI regression template must exist");

    // 1. Validate both CI templates stay safe, least-privilege, loopback-only, and reference real CLI commands
    for (name, tpl) in [
        ("github-actions-regression.yml", &gh_tpl),
        ("gitlab-ci-regression.yml", &gl_tpl),
    ] {
        assert!(tpl.contains("lc plan"), "{name} missing lc plan");
        assert!(tpl.contains("lc run"), "{name} missing lc run");
        assert!(tpl.contains("lc diagnose"), "{name} missing lc diagnose");
        assert!(tpl.contains("lc compare"), "{name} missing lc compare");
        assert!(
            tpl.contains("127.0.0.1:8080"),
            "{name} should default to loopback"
        );
        assert!(
            tpl.contains("comparison.md"),
            "{name} should publish comparison.md PR/MR summary"
        );
        assert!(
            !tpl.contains("--allow-remote-host"),
            "{name} must not authorize remote hosts by default"
        );
    }
    assert!(gh_tpl.contains("contents: read"));
    assert!(gh_tpl.contains("pull-requests: write"));
    assert!(gh_tpl.contains("sha256sum -c"));
    assert!(gl_tpl.contains("ghcr.io/huahill/load-compass"));
    assert!(gl_tpl.contains("when: always"));

    // 2. Exercise the exact CI compare regression gate offline: pass (exit 0) vs regression (exit 3) + PR Markdown
    let tmp = TempDir::new("m4-3-ci-gate");
    let syn = root.join("examples/l1.5-synthetic");
    let base_diag = read_json_file(&syn.join("baseline-diagnosis.json"));
    let mut pass_diag = base_diag.clone();
    pass_diag["target"]["revision"] = json!("v2-pr-pass");
    pass_diag["facts"]["runtime_params"] = json!({"db_pool_max": "20"});

    let mut reg_diag = base_diag.clone();
    reg_diag["target"]["revision"] = json!("v2-pr-regressed");
    reg_diag["facts"]["latency_ms"]["p95"] = json!(420.0);
    reg_diag["facts"]["runtime_params"] = json!({"db_pool_max": "8"});

    let mut base_with_param = base_diag;
    base_with_param["facts"]["runtime_params"] = json!({"db_pool_max": "20"});

    let base_p = tmp.path().join("base.json");
    let pass_p = tmp.path().join("pass.json");
    let reg_p = tmp.path().join("regressed.json");
    write_json_file(&base_p, &base_with_param);
    write_json_file(&pass_p, &pass_diag);
    write_json_file(&reg_p, &reg_diag);

    let out_pass = tmp.path().join("ci-pass");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "compare",
            "--baseline",
            base_p.to_str().unwrap(),
            "--candidate",
            pass_p.to_str().unwrap(),
            "--baseline-meta",
            syn.join("baseline-meta.json").to_str().unwrap(),
            "--candidate-meta",
            syn.join("candidate-meta.json").to_str().unwrap(),
            "--criteria",
            syn.join("regression-criteria.json").to_str().unwrap(),
            "--out",
            out_pass.to_str().unwrap(),
        ]),
        0
    );
    let pass_md = fs::read_to_string(out_pass.join("comparison.md")).unwrap();
    assert!(pass_md.contains("no_regression"));

    let out_reg = tmp.path().join("ci-regressed");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "compare",
            "--baseline",
            base_p.to_str().unwrap(),
            "--candidate",
            reg_p.to_str().unwrap(),
            "--baseline-meta",
            syn.join("baseline-meta.json").to_str().unwrap(),
            "--candidate-meta",
            syn.join("candidate-meta.json").to_str().unwrap(),
            "--criteria",
            syn.join("regression-criteria.json").to_str().unwrap(),
            "--out",
            out_reg.to_str().unwrap(),
        ]),
        3
    );
    let reg_md = fs::read_to_string(out_reg.join("comparison.md")).unwrap();
    assert!(reg_md.contains("regressed"));
    assert!(reg_md.contains("db_pool_max"));
    let reg_html = fs::read_to_string(out_reg.join("report.html")).unwrap();
    assert_safe_html(&reg_html);
}

#[test]
fn m5_1_sharded_run_and_offline_merge_accuracy_and_guards() {
    use std::collections::HashSet;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let seen_paths: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_clone = Arc::clone(&seen_paths);

    // Loopback server with bimodal latency (/fast immediate vs /slow ~45ms) so naive percentile
    // averaging would fail and Windows 15.6ms timer granularity does not distort the fast tier.
    let (addr, server_handle) = rt.block_on(spawn_server(move |req| {
        let seen = Arc::clone(&seen_clone);
        async move {
            let path = req.uri().path().to_string();
            seen.lock().unwrap().push(path.clone());
            if path.starts_with("/slow") {
                tokio::time::sleep(std::time::Duration::from_millis(45)).await;
                json_resp(StatusCode::OK, json!({"kind": "slow", "ok": true}))
            } else {
                json_resp(StatusCode::OK, json!({"kind": "fast", "ok": true}))
            }
        }
    }));
    let base_url = format!("http://{addr}");

    let tmp = TempDir::new("m5-1-sharded-merge");
    let spec_path = tmp.path().join("spec.json");
    // 25 rps is intentionally not divisible by 3 shards (9 + 8 + 8 = 25, 50 total iterations over 2s).
    let spec = json!({
        "schema": 1,
        "target": {
            "service": "catalog-api",
            "environment": "shard-lab",
            "revision": "v1-sharded"
        },
        "load": {
            "iterations_per_second": 25,
            "duration_seconds": 2,
            "max_total_requests": 100,
            "max_concurrency": 15,
            "retries": 0,
            "redirects": 0
        },
        "scenarios": [{
            "name": "bimodal-weighted",
            "selection": "weighted",
            "steps": [
                {
                    "name": "fast-read",
                    "method": "GET",
                    "path": "/fast",
                    "weight": 3,
                    "effect": "read",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "json_type", "path": "$.ok", "equals": "boolean"}
                    ]
                },
                {
                    "name": "slow-read",
                    "method": "GET",
                    "path": "/slow",
                    "weight": 2,
                    "effect": "read",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "json_type", "path": "$.ok", "equals": "boolean"}
                    ]
                }
            ]
        }]
    });
    write_json_file(&spec_path, &spec);

    let plan_dir = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap(),
        ]),
        0
    );
    let plan_json = plan_dir.join("plan.json");

    // Launch all 3 shards concurrently against the loopback target.
    let mut handles = Vec::new();
    for idx in 1..=3 {
        let pj = plan_json.clone();
        let base = base_url.clone();
        let sdir = tmp.path().join(format!("shard-{idx}"));
        let shard_arg = format!("{idx}/3");
        handles.push(std::thread::spawn(move || {
            let code = run_from_args([
                "lc",
                "-q",
                "run",
                "--plan",
                pj.to_str().unwrap(),
                "--scenario",
                "bimodal-weighted",
                "--base-url",
                &base,
                "--shard",
                &shard_arg,
                "--run-group",
                "grp-sharded-1",
                "--out",
                sdir.to_str().unwrap(),
            ]);
            (idx, code, sdir)
        }));
    }

    let mut shard_dirs = Vec::new();
    let mut sum_actual = 0_u64;
    let mut sum_biz_ok = 0_u64;
    let mut sum_planned = 0_u64;
    for h in handles {
        let (idx, code, sdir) = h.join().unwrap();
        assert_eq!(code, 0, "shard {idx}/3 should succeed");
        let exec = read_json_file(&sdir.join("execution.json"));
        assert_eq!(exec["shard"]["index"], idx);
        assert_eq!(exec["shard"]["total"], 3);
        assert_eq!(exec["shard"]["run_group"], "grp-sharded-1");
        sum_planned += exec["summary"]["planned_iterations"].as_u64().unwrap();
        sum_actual += exec["summary"]["actual_requests"].as_u64().unwrap();
        sum_biz_ok += exec["summary"]["business_ok_requests"].as_u64().unwrap();
        let metrics = read_json_file(&sdir.join("metrics.json"));
        assert!(metrics["histograms"]["overall"]["count"].as_u64().unwrap() > 0);
        shard_dirs.push(sdir);
    }
    server_handle.abort();
    assert_eq!(sum_planned, 50);
    assert_eq!(sum_actual, 50);
    assert_eq!(sum_biz_ok, 50);

    // 1. Incomplete shard set (missing shard 3/3) must be rejected.
    let bad_merge = tmp.path().join("merge-incomplete");
    assert_eq!(
        run_from_args([
            "lc",
            "merge",
            "--input",
            shard_dirs[0].to_str().unwrap(),
            "--input",
            shard_dirs[1].to_str().unwrap(),
            "--out",
            bad_merge.to_str().unwrap(),
        ]),
        2
    );
    assert!(!bad_merge.exists());

    // 2. Complete 3-shard offline merge must conserve 4-layer counts, step weights, and HDR percentiles.
    let merged_dir = tmp.path().join("merged");
    assert_eq!(
        run_from_args([
            "lc",
            "merge",
            "--input",
            shard_dirs[0].to_str().unwrap(),
            "--input",
            shard_dirs[1].to_str().unwrap(),
            "--input",
            shard_dirs[2].to_str().unwrap(),
            "--out",
            merged_dir.to_str().unwrap(),
        ]),
        0
    );

    let merged_exec = read_json_file(&merged_dir.join("execution.json"));
    let merged_metrics = read_json_file(&merged_dir.join("metrics.json"));
    assert_eq!(merged_exec["status"], "passed");
    assert_eq!(merged_exec["load"]["iterations_per_second"], 25);
    assert_eq!(merged_exec["load"]["iterations"], 50);
    assert_eq!(merged_exec["summary"]["planned_iterations"], 50);
    assert_eq!(merged_exec["summary"]["actual_requests"], 50);
    assert_eq!(merged_exec["summary"]["business_ok_requests"], 50);
    assert_eq!(merged_exec["summary"]["http_failed_requests"], 0);
    assert_eq!(merged_exec["sharding"]["merged"], true);
    assert_eq!(merged_exec["sharding"]["total_shards"], 3);
    assert_eq!(merged_exec["sharding"]["histogram_fallback"], false);
    assert_eq!(merged_metrics["run"], merged_exec["run"]);

    // Verify exact weighted step conservation (3:2 over 50 iterations => 30 fast, 20 slow).
    let by_step = merged_exec["summary"]["by_step"].as_array().unwrap();
    let fast_step = by_step.iter().find(|s| s["name"] == "fast-read").unwrap();
    let slow_step = by_step.iter().find(|s| s["name"] == "slow-read").unwrap();
    assert_eq!(fast_step["requests"], 30);
    assert_eq!(slow_step["requests"], 20);
    // Bimodal check: P50 stays near fast tier (< 15ms), P95 reflects slow tier (>= 35ms).
    let merged_p50 = merged_exec["summary"]["latency_ms"]["p50"]
        .as_f64()
        .unwrap();
    let merged_p95 = merged_exec["summary"]["latency_ms"]["p95"]
        .as_f64()
        .unwrap();
    let merged_max = merged_exec["summary"]["latency_ms"]["max"]
        .as_f64()
        .unwrap();
    assert!(merged_p50 < 15.0, "expected fast P50, got {merged_p50}");
    assert!(merged_p95 >= 35.0, "expected slow P95, got {merged_p95}");
    assert!(merged_max >= merged_p95);

    // Verify merged execution feeds seamlessly into lc diagnose + lc report.
    let diag_dir = tmp.path().join("diag-merged");
    let diag_code = run_from_args([
        "lc",
        "--lang",
        "en",
        "diagnose",
        "--execution",
        merged_dir.join("execution.json").to_str().unwrap(),
        "--out",
        diag_dir.to_str().unwrap(),
    ]);
    assert!(matches!(diag_code, 0 | 3));
    let diag_doc = read_json_file(&diag_dir.join("diagnosis.json"));
    assert_eq!(diag_doc["facts"]["http"]["observed_requests"], 50);

    let rep_dir = tmp.path().join("report-merged");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "report",
            "--diagnosis",
            diag_dir.join("diagnosis.json").to_str().unwrap(),
            "--metrics",
            merged_dir.join("metrics.json").to_str().unwrap(),
            "--out",
            rep_dir.to_str().unwrap(),
        ]),
        0
    );
    let rep_html = fs::read_to_string(rep_dir.join("report.html")).unwrap();
    assert_safe_html(&rep_html);

    // 3. Single-shard generator CPU saturation MUST NOT be masked by averaging across healthy shards.
    let sat_dirs: Vec<PathBuf> = (1..=3)
        .map(|i| tmp.path().join(format!("sat-shard-{i}")))
        .collect();
    for (i, dst) in sat_dirs.iter().enumerate() {
        fs::create_dir_all(dst).unwrap();
        let src_exec = read_json_file(&shard_dirs[i].join("execution.json"));
        let mut src_metrics = read_json_file(&shard_dirs[i].join("metrics.json"));
        let ts0 = src_exec["window"]["started_unix"].as_i64().unwrap();
        let cpu = if i == 2 { 0.96 } else { 0.25 };
        src_metrics["generator_headroom"] = json!({
            "source": "procfs",
            "samples": [
                {"ts": ts0, "cpu_ratio": cpu, "memory_ratio": 0.40},
                {"ts": ts0 + 1, "cpu_ratio": cpu, "memory_ratio": 0.40}
            ]
        });
        write_json_file(&dst.join("execution.json"), &src_exec);
        write_json_file(&dst.join("metrics.json"), &src_metrics);
    }
    let sat_merged = tmp.path().join("sat-merged");
    assert_eq!(
        run_from_args([
            "lc",
            "merge",
            "--input",
            sat_dirs[0].to_str().unwrap(),
            "--input",
            sat_dirs[1].to_str().unwrap(),
            "--input",
            sat_dirs[2].to_str().unwrap(),
            "--out",
            sat_merged.to_str().unwrap(),
        ]),
        0
    );
    let sat_metrics = read_json_file(&sat_merged.join("metrics.json"));
    let max_cpu = sat_metrics["generator_headroom"]["samples"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["cpu_ratio"].as_f64())
        .fold(0.0_f64, f64::max);
    assert!(
        max_cpu >= 0.95,
        "merged generator headroom must preserve worst-shard CPU, got {max_cpu}"
    );
    let sat_diag = tmp.path().join("sat-diag");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "diagnose",
            "--execution",
            sat_merged.join("execution.json").to_str().unwrap(),
            "--out",
            sat_diag.to_str().unwrap(),
        ]),
        3
    );
    let sat_diag_doc = read_json_file(&sat_diag.join("diagnosis.json"));
    assert_eq!(sat_diag_doc["verdict"], "invalid_measurement");
    let codes: HashSet<&str> = sat_diag_doc["counterexamples"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["code"].as_str())
        .collect();
    assert!(
        codes.contains("GENERATOR_SATURATED"),
        "expected GENERATOR_SATURATED when 1 of 3 shards saturated, got {codes:?}"
    );

    // Silence unused seen_paths warning while asserting exact total hit count.
    assert_eq!(seen_paths.lock().unwrap().len(), 50);
}

#[test]
fn m5_2_l3_progressive_democking_shadow_plan_and_retry_storm_attribution() {
    use std::collections::HashSet;

    let root = repo_root();
    let l3_dir = root.join("examples/l3-progressive-democking");
    let shadow_spec = l3_dir.join("l3-shadow-routing.example.json");
    let storm_dir = l3_dir.join("retry-storm-synthetic");
    let tmp = TempDir::new("m5-2-l3-democking");

    // 1. Shadow-routing L3 plan passes offline safety review cleanly (`status == "ready"`).
    let plan_out = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "plan",
            "--spec",
            shadow_spec.to_str().unwrap(),
            "--out",
            plan_out.to_str().unwrap(),
        ]),
        0
    );
    let plan_doc = read_json_file(&plan_out.join("plan.json"));
    assert_eq!(plan_doc["status"], "ready");
    assert_eq!(plan_doc["level"], "L3");

    // 2. Retry-storm & backpressure synthetic L3 fixture triggers CHAIN_HOP_BOTTLENECK,
    //    CHAIN_RETRY_STORM, CHAIN_RETRY_AMPLIFICATION, and CHAIN_MOCK_BOUNDARY in both EN and ZH.
    for lang in ["en", "zh"] {
        let diag_out = tmp.path().join(format!("diag-{lang}"));
        let code = run_from_args([
            "lc",
            "--lang",
            lang,
            "diagnose",
            "--execution",
            storm_dir.join("execution.json").to_str().unwrap(),
            "--service",
            storm_dir.join("service-summary.json").to_str().unwrap(),
            "--out",
            diag_out.to_str().unwrap(),
        ]);
        assert_eq!(
            code, 3,
            "failed L3 retry-storm run must not verify lower bound"
        );
        let diag = read_json_file(&diag_out.join("diagnosis.json"));
        let ca = &diag["facts"]["chain_analysis"];
        assert_eq!(ca["bottleneck_hop"]["service"], "inventory-service");
        assert_eq!(ca["resilience"]["total_retries"], 14);
        assert!(ca["resilience"]["total_hop_timeouts"].as_i64().unwrap() >= 3);
        assert!(ca["resilience"]["total_hop_backpressure"].as_i64().unwrap() >= 4);

        let hyp_codes: HashSet<&str> = diag["hypotheses"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|h| h["code"].as_str())
            .collect();
        assert!(
            hyp_codes.contains("CHAIN_HOP_BOTTLENECK"),
            "missing CHAIN_HOP_BOTTLENECK in {lang}: {hyp_codes:?}"
        );
        assert!(
            hyp_codes.contains("CHAIN_RETRY_STORM"),
            "missing CHAIN_RETRY_STORM in {lang}: {hyp_codes:?}"
        );

        let ce_codes: HashSet<&str> = diag["counterexamples"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["code"].as_str())
            .collect();
        assert!(ce_codes.contains("CHAIN_RETRY_AMPLIFICATION"));
        assert!(ce_codes.contains("CHAIN_MOCK_BOUNDARY"));

        let rep_out = tmp.path().join(format!("report-{lang}"));
        assert_eq!(
            run_from_args([
                "lc",
                "--lang",
                lang,
                "report",
                "--diagnosis",
                diag_out.join("diagnosis.json").to_str().unwrap(),
                "--metrics",
                storm_dir.join("metrics.json").to_str().unwrap(),
                "--out",
                rep_out.to_str().unwrap(),
            ]),
            0
        );
        let html = fs::read_to_string(rep_out.join("report.html")).unwrap();
        assert_safe_html(&html);
        if lang == "en" {
            assert!(html.contains("Cross-Service Retry Storm"));
        } else {
            assert!(html.contains("跨服务重试风暴"));
        }
    }
}

#[test]
fn http3_native_quic_and_unified_rustls_ca_cert_end_to_end() {
    use bytes::Bytes;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    let tmp = TempDir::new("http3-rustls");

    // 1. Generate ephemeral localhost/127.0.0.1 self-signed cert in TempDir (zero committed secrets)
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .expect("generate ephemeral localhost cert");
    let cert_pem = certified.cert.pem();
    let cert_der = CertificateDer::from(certified.cert.der().to_vec());
    let key_der =
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certified.key_pair.serialize_der()));
    let ca_cert_path = tmp.path().join("ephemeral-ca.pem");
    fs::write(&ca_cert_path, &cert_pem).unwrap();

    // 2. Spin up loopback QUIC/HTTP3 server on 127.0.0.1:0
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let conn_count = Arc::new(AtomicUsize::new(0));
    let req_count = Arc::new(AtomicUsize::new(0));
    let traceparents: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let (port, shutdown_tx) = rt.block_on({
        let conn_count = Arc::clone(&conn_count);
        let req_count = Arc::clone(&req_count);
        let traceparents = Arc::clone(&traceparents);
        async move {
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut srv_tls = rustls::ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![cert_der], key_der)
                .unwrap();
            srv_tls.alpn_protocols = vec![b"h3".to_vec()];
            let quic_srv = quinn::crypto::rustls::QuicServerConfig::try_from(srv_tls).unwrap();
            let server_config = quinn::ServerConfig::with_crypto(Arc::new(quic_srv));
            let endpoint =
                quinn::Endpoint::server(server_config, "127.0.0.1:0".parse().unwrap()).unwrap();
            let local_port = endpoint.local_addr().unwrap().port();
            let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();

            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = &mut rx => {
                            endpoint.close(0u32.into(), b"done");
                            break;
                        }
                        incoming = endpoint.accept() => {
                            let Some(incoming) = incoming else { break };
                            let conn_count = Arc::clone(&conn_count);
                            let req_count = Arc::clone(&req_count);
                            let traceparents = Arc::clone(&traceparents);
                            tokio::spawn(async move {
                                let Ok(connection) = incoming.await else { return };
                                conn_count.fetch_add(1, Ordering::SeqCst);
                                let Ok(mut h3_conn) =
                                    h3::server::Connection::new(h3_quinn::Connection::new(connection))
                                        .await
                                else {
                                    return;
                                };
                                while let Ok(Some(resolver)) = h3_conn.accept().await {
                                    let req_count = Arc::clone(&req_count);
                                    let traceparents = Arc::clone(&traceparents);
                                    tokio::spawn(async move {
                                        let Ok((req, mut stream)) = resolver.resolve_request().await else {
                                            return;
                                        };
                                        req_count.fetch_add(1, Ordering::SeqCst);
                                        if let Some(tp) = req
                                            .headers()
                                            .get("traceparent")
                                            .and_then(|v| v.to_str().ok())
                                        {
                                            traceparents.lock().unwrap().push(tp.to_string());
                                        }
                                        // Drain any request body frames
                                        while let Ok(Some(_)) = stream.recv_data().await {}
                                        let payload = Bytes::from_static(
                                            br#"{"items":[1,2,3],"protocol":"http3"}"#,
                                        );
                                        let resp = http::Response::builder()
                                            .status(http::StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .body(())
                                            .unwrap();
                                        if stream.send_response(resp).await.is_ok() {
                                            let _ = stream.send_data(payload).await;
                                            let _ = stream.finish().await;
                                        }
                                    });
                                }
                            });
                        }
                    }
                }
            });

            (local_port, tx)
        }
    });

    // 3. `lc plan` accepts `"protocol": "http3"` cleanly
    let spec_path = tmp.path().join("h3-spec.json");
    write_json_file(
        &spec_path,
        &json!({
            "schema": 1,
            "level": "L1",
            "target": {"service": "edge-gateway", "environment": "lab", "revision": "v1"},
            "load": {
                "iterations_per_second": 6,
                "duration_seconds": 2,
                "max_total_requests": 50,
                "max_concurrency": 4
            },
            "scenarios": [{
                "name": "h3_read",
                "protocol": "http3",
                "steps": [{
                    "name": "list_h3",
                    "method": "GET",
                    "path": "/api/h3/items",
                    "effect": "read",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "json_value", "path": "$.protocol", "equals": "http3"}
                    ]
                }]
            }]
        }),
    );
    let plan_dir = tmp.path().join("plan-h3");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap(),
        ]),
        0
    );
    let plan_doc = read_json_file(&plan_dir.join("plan.json"));
    assert_eq!(plan_doc["status"], "ready");

    // 4. `lc run` rejects non-HTTPS base_url when any step uses `protocol: "http3"`
    let bad_http_out = tmp.path().join("run-bad-http");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "h3_read",
            "--base-url",
            &format!("http://127.0.0.1:{port}"),
            "--out",
            bad_http_out.to_str().unwrap(),
        ]),
        2,
        "http3 over plain http:// must be rejected pre-flight"
    );

    // 5. `lc run` with `--ca-cert` executes real QUIC/HTTP3 requests, reuses QUIC conn, sends W3C traceparent
    let run_h3_out = tmp.path().join("run-h3-ok");
    let code = run_from_args([
        "lc",
        "-q",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "h3_read",
        "--base-url",
        &format!("https://127.0.0.1:{port}"),
        "--ca-cert",
        ca_cert_path.to_str().unwrap(),
        "--out",
        run_h3_out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "http3 run with --ca-cert should succeed");
    let exec_out = read_json_file(&run_h3_out.join("execution.json"));
    assert_eq!(exec_out["status"], "passed");
    let total_reqs = exec_out["summary"]["actual_requests"].as_u64().unwrap();
    assert!(
        total_reqs >= 8,
        "expected >=8 h3 requests, got {total_reqs}"
    );
    assert_eq!(exec_out["summary"]["http_failed_requests"], 0);
    assert_eq!(exec_out["summary"]["business_failed_requests"], 0);
    assert_eq!(exec_out["summary"]["business_ok_requests"], total_reqs);
    let server_reqs = req_count.load(Ordering::SeqCst);
    let server_conns = conn_count.load(Ordering::SeqCst);
    assert_eq!(server_reqs as u64, total_reqs);
    assert!(
        server_conns <= 4,
        "expected multiplexed QUIC connection reuse across {total_reqs} requests, saw {server_conns} connections"
    );
    let tps = traceparents.lock().unwrap().clone();
    assert_eq!(tps.len(), server_reqs);
    assert!(tps.iter().all(|tp| tp.starts_with("00-")));
    assert!(exec_out["summary"]["timing_breakdown_ms"]["waiting"]["p95"]
        .as_f64()
        .is_some());
    assert!(
        exec_out["summary"]["timing_breakdown_ms"]["tls_handshaking"]["max"]
            .as_f64()
            .unwrap()
            > 0.0
    );

    // 6. `lc run` WITHOUT `--ca-cert` against self-signed QUIC server MUST fail TLS verification
    let run_untrusted_out = tmp.path().join("run-h3-untrusted");
    let untrusted_code = run_from_args([
        "lc",
        "-q",
        "run",
        "--plan",
        plan_dir.join("plan.json").to_str().unwrap(),
        "--scenario",
        "h3_read",
        "--base-url",
        &format!("https://127.0.0.1:{port}"),
        "--out",
        run_untrusted_out.to_str().unwrap(),
    ]);
    assert_ne!(
        untrusted_code, 0,
        "untrusted self-signed QUIC cert must fail verification when --ca-cert is omitted"
    );
    let untrusted_exec = read_json_file(&run_untrusted_out.join("execution.json"));
    assert!(
        untrusted_exec["summary"]["http_failed_requests"]
            .as_u64()
            .unwrap_or(0)
            > 0
    );
    let err_breakdown = untrusted_exec["summary"]["error_breakdown"]
        .as_array()
        .expect("untrusted QUIC run must populate summary.error_breakdown");
    assert!(
        err_breakdown
            .iter()
            .any(|e| e["code"] == "tls_certificate_error"
                && e["count"].as_u64().unwrap_or(0) >= 1
                && e["sample"].as_str().unwrap_or("").contains("--ca-cert")),
        "expected tls_certificate_error with --ca-cert hint in error_breakdown: {err_breakdown:?}"
    );
    // Diagnose & render EN/ZH HTML reports on the untrusted QUIC run to confirm error_breakdown visibility
    for lang in ["en", "zh"] {
        let diag_dir = tmp.path().join(format!("diag-untrusted-{lang}"));
        let _ = run_from_args([
            "lc",
            "--lang",
            lang,
            "diagnose",
            "--execution",
            run_untrusted_out.join("execution.json").to_str().unwrap(),
            "--out",
            diag_dir.to_str().unwrap(),
        ]);
        let diag_md = fs::read_to_string(diag_dir.join("diagnosis.md")).unwrap();
        assert!(diag_md.contains("tls_certificate_error"));
        let rep_dir = tmp.path().join(format!("report-untrusted-{lang}"));
        assert_eq!(
            run_from_args([
                "lc",
                "--lang",
                lang,
                "report",
                "--diagnosis",
                diag_dir.join("diagnosis.json").to_str().unwrap(),
                "--metrics",
                run_untrusted_out.join("metrics.json").to_str().unwrap(),
                "--out",
                rep_dir.to_str().unwrap(),
            ]),
            0
        );
        let html = fs::read_to_string(rep_dir.join("report.html")).unwrap();
        assert_safe_html(&html);
        assert!(html.contains("tls_certificate_error"));
        assert!(html.contains("--ca-cert"));
        if lang == "en" {
            assert!(html.contains("Transport &amp; HTTP Error Breakdown"));
        } else {
            assert!(html.contains("传输与 HTTP 错误分布"));
        }
    }

    // 7. `lc quick --protocol http3 --ca-cert ...` succeeds end-to-end; plain http:// rejected
    let quick_bad = tmp.path().join("quick-h3-bad");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "quick",
            "--url",
            &format!("http://127.0.0.1:{port}/api/h3/items"),
            "--protocol",
            "http3",
            "--rate",
            "2",
            "--duration",
            "1",
            "--out",
            quick_bad.to_str().unwrap(),
        ]),
        2
    );

    let quick_ok = tmp.path().join("quick-h3-ok");
    let qcode = run_from_args([
        "lc",
        "-q",
        "quick",
        "--url",
        &format!("https://127.0.0.1:{port}/api/h3/items"),
        "--protocol",
        "http3",
        "--ca-cert",
        ca_cert_path.to_str().unwrap(),
        "--rate",
        "4",
        "--duration",
        "2",
        "--max-concurrency",
        "2",
        "--out",
        quick_ok.to_str().unwrap(),
    ]);
    assert_eq!(qcode, 0, "lc quick --protocol http3 should succeed");
    let qexec = read_json_file(&quick_ok.join("execution.json"));
    assert_eq!(qexec["status"], "passed");
    assert_eq!(qexec["steps"][0]["protocol"], "http3");
    assert_eq!(qexec["summary"]["http_failed_requests"], 0);
    assert_eq!(qexec["summary"]["business_failed_requests"], 0);
    assert!(quick_ok.join("metrics.json").exists());

    // 8. Missing/invalid --ca-cert fails fast with exit code 2
    let bad_ca_out = tmp.path().join("quick-bad-ca");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "quick",
            "--url",
            &format!("https://127.0.0.1:{port}/api/h3/items"),
            "--protocol",
            "http3",
            "--ca-cert",
            tmp.path().join("does-not-exist.pem").to_str().unwrap(),
            "--out",
            bad_ca_out.to_str().unwrap(),
        ]),
        2
    );

    // 9. Unified rustls TLS also serves HTTPS HTTP/1.1 and HTTP/2 (ALPN h2) with --ca-cert
    let cert_der_h12 = CertificateDer::from(certified.cert.der().to_vec());
    let key_der_h12 =
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certified.key_pair.serialize_der()));
    let (tls_tcp_port, tcp_shutdown) = rt.block_on(async move {
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut srv_tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert_der_h12], key_der_h12)
            .unwrap();
        srv_tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(srv_tls));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p = listener.local_addr().unwrap().port();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    Ok((stream, _)) = listener.accept() => {
                        let acc = acceptor.clone();
                        tokio::spawn(async move {
                            let Ok(tls_stream) = acc.accept(stream).await else { return };
                            let is_h2 = tls_stream.get_ref().1.alpn_protocol() == Some(b"h2");
                            let io = hyper_util::rt::TokioIo::new(tls_stream);
                            let svc = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| async move {
                                let ver = match req.version() {
                                    http::Version::HTTP_2 => "http2",
                                    _ => "http1",
                                };
                                let body = format!(r#"{{"protocol":"{ver}"}}"#);
                                Ok::<_, std::convert::Infallible>(
                                    hyper::Response::builder()
                                        .status(http::StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(http_body_util::Full::new(Bytes::from(body)))
                                        .unwrap(),
                                )
                            });
                            if is_h2 {
                                let _ = hyper::server::conn::http2::Builder::new(
                                    hyper_util::rt::TokioExecutor::new(),
                                )
                                .serve_connection(io, svc)
                                .await;
                            } else {
                                let _ = hyper::server::conn::http1::Builder::new()
                                    .serve_connection(io, svc)
                                    .await;
                            }
                        });
                    }
                }
            }
        });
        (p, tx)
    });

    for proto in ["http1", "http2"] {
        let q_dir = tmp.path().join(format!("quick-{proto}-tls"));
        assert_eq!(
            run_from_args([
                "lc",
                "-q",
                "quick",
                "--url",
                &format!("https://127.0.0.1:{tls_tcp_port}/tls-check"),
                "--protocol",
                proto,
                "--ca-cert",
                ca_cert_path.to_str().unwrap(),
                "--expect-contains",
                &format!(r#""protocol":"{proto}""#),
                "--rate",
                "2",
                "--duration",
                "1",
                "--out",
                q_dir.to_str().unwrap(),
            ]),
            0,
            "unified rustls HTTPS must pass for {proto}"
        );
    }

    let _ = tcp_shutdown.send(());
    let _ = shutdown_tx.send(());
}

#[test]
fn suite_executive_report_multi_diagnosis_en_zh_and_mcp() {
    let tmp = TempDir::new("lc-suite-report");
    let d1 = tmp.path().join("diag-read.json");
    let d2 = tmp.path().join("diag-write.json");
    let d3 = tmp.path().join("diag-peak.json");

    let read_doc = json!({
        "schema": 1,
        "level": "L1",
        "run": "run-read-1",
        "target": {"service": "orders-api", "environment": "staging", "revision": "v1.3.1"},
        "scenario": "read-mix",
        "verdict": "verified_lower_bound",
        "facts": {
            "planned": {"level": "L1", "requests_per_second": 150.0, "duration_seconds": 45, "requests": 6750},
            "arrival": {"steady_rps": 149.8, "actual_requests": 6750, "dropped_iterations": 0, "arrival_ratio": 0.999},
            "business": {"request_success_rate": 1.0, "failed_requests": 0},
            "http": {"success_rate": 1.0, "failed_requests": 0, "observed_requests": 6750},
            "latency_ms": {"p50": 5.2, "p95": 10.9, "p99": 16.0, "max": 22.0, "observed": 6750},
            "service": {
                "oom_detected": false,
                "diagnostics": {"restarts_delta": 0.0},
                "metrics": {
                    "cpu": {"peak": 0.51, "peak_ratio_of_limit": 0.255, "total_limit": 2.0},
                    "memory": {"peak": 396.0, "peak_ratio_of_limit": 0.387, "total_limit": 1024.0}
                }
            },
            "dependencies": {},
            "recovery": {}
        },
        "windows": {},
        "criteria": {},
        "gaps": [],
        "retest_plan": [],
        "counterexamples": [],
        "hypotheses": [],
        "tuning_recommendations": []
    });
    let write_doc = json!({
        "schema": 1,
        "level": "L2",
        "run": "run-write-1",
        "target": {"service": "orders-api", "environment": "staging", "revision": "v1.3.1"},
        "scenario": "lifecycle-mix",
        "verdict": "verified_lower_bound",
        "facts": {
            "planned": {"level": "L2", "requests_per_second": 5.0, "duration_seconds": 60, "requests": 300},
            "arrival": {"steady_rps": 4.95, "actual_requests": 300, "dropped_iterations": 0, "arrival_ratio": 0.99},
            "business": {"request_success_rate": 1.0, "failed_requests": 0},
            "http": {"success_rate": 1.0, "failed_requests": 0, "observed_requests": 300},
            "latency_ms": {"p50": 140.0, "p95": 280.7, "p99": 350.0, "max": 420.0, "observed": 300},
            "by_step": [
                {"name": "create", "latency_ms": {"p95": 344.5}},
                {"name": "delete", "latency_ms": {"p95": 290.9}}
            ],
            "write_lifecycle": {
                "submit_ok": 300,
                "terminal_ok": 300,
                "completion_latency_ms": {"p95": 6035.5},
                "residue_check": {"passed": true, "remaining": 0}
            },
            "service": {
                "oom_detected": false,
                "diagnostics": {"restarts_delta": 0.0},
                "metrics": {
                    "cpu": {"peak": 0.98, "peak_ratio_of_limit": 0.49, "total_limit": 2.0},
                    "memory": {"peak": 540.0, "peak_ratio_of_limit": 0.527, "total_limit": 1024.0}
                }
            },
            "dependencies": {},
            "recovery": {}
        },
        "windows": {},
        "criteria": {},
        "gaps": [],
        "retest_plan": [],
        "counterexamples": [
            {"code": "DEPENDENCY_MOCKED", "severity": "limits_conclusion", "message": "mocked"}
        ],
        "hypotheses": [],
        "tuning_recommendations": []
    });
    let peak_doc = json!({
        "schema": 1,
        "level": "L2",
        "run": "run-peak-1",
        "target": {"service": "orders-api", "environment": "staging", "revision": "v1.3.1"},
        "scenario": "ceiling-probe",
        "verdict": "invalid_measurement",
        "facts": {
            "planned": {"level": "L2", "requests_per_second": 10.0, "duration_seconds": 60, "requests": 600},
            "arrival": {"steady_rps": 6.7, "actual_requests": 560, "dropped_iterations": 8, "arrival_ratio": 0.67},
            "business": {"request_success_rate": 1.0, "failed_requests": 0},
            "http": {"success_rate": 1.0, "failed_requests": 0, "observed_requests": 560},
            "latency_ms": {"p50": 148.0, "p95": 3240.4, "p99": 3697.5, "max": 4028.4, "observed": 560},
            "service": {
                "oom_detected": false,
                "diagnostics": {"restarts_delta": 0.0},
                "metrics": {
                    "cpu": {"peak": 1.83, "peak_ratio_of_limit": 0.915, "total_limit": 2.0},
                    "memory": {"peak": 557.0, "peak_ratio_of_limit": 0.544, "total_limit": 1024.0}
                }
            },
            "dependencies": {},
            "recovery": {}
        },
        "windows": {},
        "criteria": {
            "max_p95_latency_ms": 1000.0,
            "max_service_cpu_limit_ratio": 0.85,
            "max_service_memory_limit_ratio": 0.85,
            "min_arrival_ratio": 0.95,
            "min_business_success_rate": 1.0
        },
        "gaps": [],
        "retest_plan": [],
        "counterexamples": [],
        "hypotheses": [{"code": "SERVICE_RESOURCE_SATURATION"}],
        "tuning_recommendations": [{"category": "runtime_and_quota", "direction": "increase"}]
    });
    fs::write(&d1, serde_json::to_string_pretty(&read_doc).unwrap()).unwrap();
    fs::write(&d2, serde_json::to_string_pretty(&write_doc).unwrap()).unwrap();
    fs::write(&d3, serde_json::to_string_pretty(&peak_doc).unwrap()).unwrap();

    // 1. Default auto-generated EN title + labeled scenarios + prod-replicas + user-rpm
    let out_en = tmp.path().join("suite-en");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "report",
            "--diagnosis",
            &format!("Read Peak={}", d1.display()),
            "--diagnosis",
            &format!("Full Mix={}", d2.display()),
            "--diagnosis",
            &format!("Ceiling Probe={}", d3.display()),
            "--prod-replicas",
            "2",
            "--user-rpm",
            "24",
            "--out",
            out_en.to_str().unwrap(),
        ]),
        0
    );
    let suite_json = read_json_file(&out_en.join("suite.json"));
    assert_eq!(suite_json["kind"], "suite_summary");
    assert_eq!(suite_json["status"], "core_verified");
    assert_eq!(suite_json["scenario_count"], 3);
    assert_eq!(suite_json["verified_count"], 2);
    assert_eq!(suite_json["total_requests"], 7610);
    let html_en = fs::read_to_string(out_en.join("report.html")).unwrap();
    assert_safe_html(&html_en);
    assert!(html_en.contains("orders-api Performance Test Executive Summary"));
    assert!(html_en.contains("Read Peak"));
    assert!(html_en.contains("Full Mix"));
    assert!(html_en.contains("1.83C (91.5%)"));
    assert!(html_en.contains("557 MiB (54.4%)"));
    assert!(html_en.contains("Linear ref for 2 replica(s)"));
    assert!(html_en.contains("concurrent active users"));
    assert!(html_en.contains("Mocked dependency boundary"));
    assert!(html_en.contains("E2E 6.04 s"));
    assert!(html_en.contains("E2E 300/300"));
    assert!(html_en.contains("zero-residue"));
    assert!(html_en.contains("create 344.5ms"));
    // Breached P95 (3240.4 > 1000) and CPU (91.5% > 85%) are highlighted in red; arrival shortfall in amber.
    assert!(html_en.contains(r#"<strong class="suite-metric bad">3240.4 ms</strong>"#));
    assert!(html_en.contains(r#"<span class="suite-metric bad">1.83C (91.5%)</span>"#));
    assert!(html_en.contains(r#"<strong class="suite-metric warn">6.7 req/s</strong>"#));

    // 1b. threshold_breached verdict maps to bottlenecks + bad badge.
    let d4 = tmp.path().join("diag-breach.json");
    let mut breach_doc = peak_doc.clone();
    breach_doc["verdict"] = json!("threshold_breached");
    fs::write(&d4, serde_json::to_string_pretty(&breach_doc).unwrap()).unwrap();
    let out_breach = tmp.path().join("suite-breach");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "en",
            "report",
            "--diagnosis",
            &format!("Read={}", d1.display()),
            "--diagnosis",
            &format!("Breached={}", d4.display()),
            "--out",
            out_breach.to_str().unwrap(),
        ]),
        0
    );
    let breach_json = read_json_file(&out_breach.join("suite.json"));
    assert_eq!(breach_json["status"], "bottlenecks");
    let html_breach = fs::read_to_string(out_breach.join("report.html")).unwrap();
    assert!(html_breach.contains(r#"<span class="badge bad">Breached</span>"#));

    // 2. Custom title in ZH with XSS escaping check
    let out_zh = tmp.path().join("suite-zh");
    assert_eq!(
        run_from_args([
            "lc",
            "--lang",
            "zh",
            "report",
            "--diagnosis",
            &format!("Read={}", d1.display()),
            "--diagnosis",
            &format!("Write={}", d2.display()),
            "--title",
            "Orders <script>alert(1)</script> Summary",
            "--prod-replicas",
            "2",
            "--out",
            out_zh.to_str().unwrap(),
        ]),
        0
    );
    let html_zh = fs::read_to_string(out_zh.join("report.html")).unwrap();
    assert_safe_html(&html_zh);
    assert!(html_zh.contains("Orders &lt;script&gt;alert(1)&lt;/script&gt; Summary"));
    let zh_json = read_json_file(&out_zh.join("suite.json"));
    assert_eq!(zh_json["status"], "all_verified");

    // 3. Invalid flags rejected cleanly (exit 2)
    assert_eq!(
        run_from_args([
            "lc",
            "report",
            "--diagnosis",
            d1.to_str().unwrap(),
            "--diagnosis",
            d2.to_str().unwrap(),
            "--prod-replicas",
            "0",
            "--out",
            tmp.path().join("bad-rep").to_str().unwrap(),
        ]),
        2
    );
    assert_eq!(
        run_from_args([
            "lc",
            "report",
            "--diagnosis",
            d1.to_str().unwrap(),
            "--diagnosis",
            d2.to_str().unwrap(),
            "--user-rpm",
            "-1",
            "--out",
            tmp.path().join("bad-rpm").to_str().unwrap(),
        ]),
        2
    );
}

#[test]
fn auto_warmup_converges_excludes_cold_start_and_cold_start_hint_triggers_when_disabled() {
    use bytes::Bytes;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let tmp = TempDir::new("auto-warmup");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    // Loopback HTTP server with an initial cold-start latency spike (~75ms) that drops to <2ms once warmed.
    let cold_mode = Arc::new(AtomicBool::new(true));
    let cold_started = Arc::new(std::sync::Mutex::new(Instant::now()));
    let (port, shutdown_tx) = rt.block_on({
        let cold_mode = Arc::clone(&cold_mode);
        let cold_started = Arc::clone(&cold_started);
        async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = &mut rx => break,
                        Ok((stream, _)) = listener.accept() => {
                            let cm = Arc::clone(&cold_mode);
                            let cs = Arc::clone(&cold_started);
                            tokio::spawn(async move {
                                let io = hyper_util::rt::TokioIo::new(stream);
                                let svc = hyper::service::service_fn(move |_req: hyper::Request<hyper::body::Incoming>| {
                                    let cm = Arc::clone(&cm);
                                    let cs = Arc::clone(&cs);
                                    async move {
                                        let is_cold = cm.load(Ordering::Relaxed)
                                            && cs.lock().unwrap().elapsed() < Duration::from_millis(1800);
                                        if is_cold {
                                            tokio::time::sleep(Duration::from_millis(75)).await;
                                        }
                                        Ok::<_, std::convert::Infallible>(
                                            hyper::Response::builder()
                                                .status(http::StatusCode::OK)
                                                .header("content-type", "application/json")
                                                .body(http_body_util::Full::new(Bytes::from_static(br#"{"ok":true}"#)))
                                                .unwrap(),
                                        )
                                    }
                                });
                                let _ = hyper::server::conn::http1::Builder::new()
                                    .serve_connection(io, svc)
                                    .await;
                            });
                        }
                    }
                }
            });
            (port, tx)
        }
    });

    // 1. With `--warmup`: auto-converges after cold start settles, excluding cold-start spike from steady P95
    *cold_started.lock().unwrap() = Instant::now();
    cold_mode.store(true, Ordering::Relaxed);
    let wu_dir = tmp.path().join("quick-warmup");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "quick",
            "--url",
            &format!("http://127.0.0.1:{port}/api/warm"),
            "--warmup",
            "--rate",
            "10",
            "--duration",
            "2",
            "--max-concurrency",
            "8",
            "--out",
            wu_dir.to_str().unwrap(),
        ]),
        0
    );
    let wu_exec = read_json_file(&wu_dir.join("execution.json"));
    assert_eq!(wu_exec["status"], "passed");
    assert_eq!(wu_exec["warmup"]["enabled"], true);
    assert!(wu_exec["warmup"]["warmup_requests"].as_u64().unwrap() >= 10);
    let steady_p95 = wu_exec["summary"]["latency_ms"]["p95"].as_f64().unwrap();
    assert!(
        steady_p95 < 45.0,
        "expected warmup to exclude 75ms cold-start spike, got steady P95={steady_p95}ms"
    );

    // Render EN/ZH diagnosis & report with warmup notice
    for lang in ["en", "zh"] {
        let diag_dir = tmp.path().join(format!("diag-wu-{lang}"));
        let _ = run_from_args([
            "lc",
            "--lang",
            lang,
            "diagnose",
            "--execution",
            wu_dir.join("execution.json").to_str().unwrap(),
            "--out",
            diag_dir.to_str().unwrap(),
        ]);
        let md = fs::read_to_string(diag_dir.join("diagnosis.md")).unwrap();
        let rep_dir = tmp.path().join(format!("rep-wu-{lang}"));
        assert_eq!(
            run_from_args([
                "lc",
                "--lang",
                lang,
                "report",
                "--diagnosis",
                diag_dir.join("diagnosis.json").to_str().unwrap(),
                "--metrics",
                wu_dir.join("metrics.json").to_str().unwrap(),
                "--out",
                rep_dir.to_str().unwrap(),
            ]),
            0
        );
        let html = fs::read_to_string(rep_dir.join("report.html")).unwrap();
        assert_safe_html(&html);
        if lang == "en" {
            assert!(md.contains("Auto-Warmup"));
            assert!(html.contains("Auto-Warmup"));
        } else {
            assert!(md.contains("自动稳态预热"));
            assert!(html.contains("自动"));
        }
    }

    // 2. Without `--warmup` on a cold-start run (7s so >=6 buckets): diagnose detects cold-start skew & advises `--warmup`
    *cold_started.lock().unwrap() = Instant::now();
    cold_mode.store(true, Ordering::Relaxed);
    let cold_dir = tmp.path().join("quick-cold");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "quick",
            "--url",
            &format!("http://127.0.0.1:{port}/api/cold"),
            "--rate",
            "8",
            "--duration",
            "7",
            "--max-concurrency",
            "8",
            "--out",
            cold_dir.to_str().unwrap(),
        ]),
        0
    );
    for lang in ["en", "zh"] {
        let diag_dir = tmp.path().join(format!("diag-cold-{lang}"));
        let _ = run_from_args([
            "lc",
            "--lang",
            lang,
            "diagnose",
            "--execution",
            cold_dir.join("execution.json").to_str().unwrap(),
            "--out",
            diag_dir.to_str().unwrap(),
        ]);
        let diag = read_json_file(&diag_dir.join("diagnosis.json"));
        assert_eq!(
            diag["facts"]["cold_start_hint"]["detected"], true,
            "expected cold_start_hint.detected == true in {lang}: {}",
            diag["facts"]
        );
        let md = fs::read_to_string(diag_dir.join("diagnosis.md")).unwrap();
        assert!(md.contains("--warmup"));
        let rep_dir = tmp.path().join(format!("rep-cold-{lang}"));
        assert_eq!(
            run_from_args([
                "lc",
                "--lang",
                lang,
                "report",
                "--diagnosis",
                diag_dir.join("diagnosis.json").to_str().unwrap(),
                "--metrics",
                cold_dir.join("metrics.json").to_str().unwrap(),
                "--out",
                rep_dir.to_str().unwrap(),
            ]),
            0
        );
        let html = fs::read_to_string(rep_dir.join("report.html")).unwrap();
        assert_safe_html(&html);
        assert!(html.contains("--warmup"));
    }

    // 3. `--warmup` + `--shard` rejected cleanly (exit 2)
    let shard_bad = tmp.path().join("run-wu-shard-bad");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "run",
            "--plan",
            wu_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "quick",
            "--base-url",
            &format!("http://127.0.0.1:{port}"),
            "--warmup",
            "--shard",
            "1/2",
            "--out",
            shard_bad.to_str().unwrap(),
        ]),
        2
    );

    let _ = shutdown_tx.send(());
}

#[test]
fn sse_native_streaming_ttft_events_done_marker_and_quick_probe_e2e() {
    use bytes::Bytes;
    use hyper::body::Frame;
    use std::convert::Infallible;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use std::time::Duration;

    struct ChanBody(tokio::sync::mpsc::Receiver<Bytes>);
    impl hyper::body::Body for ChanBody {
        type Data = Bytes;
        type Error = Infallible;
        fn poll_frame(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
            match self.0.poll_recv(cx) {
                Poll::Ready(Some(b)) => Poll::Ready(Some(Ok(Frame::data(b)))),
                Poll::Ready(None) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            }
        }
    }

    let tmp = TempDir::new("sse-native");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    // Loopback SSE server simulating an LLM streaming endpoint (initial TTFT delay + 3 tokens + [DONE])
    let (port, shutdown_tx) = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    Ok((stream, _)) = listener.accept() => {
                        tokio::spawn(async move {
                            let io = hyper_util::rt::TokioIo::new(stream);
                            let svc = hyper::service::service_fn(|_req: hyper::Request<hyper::body::Incoming>| async {
                                let (chunk_tx, chunk_rx) = tokio::sync::mpsc::channel::<Bytes>(8);
                                tokio::spawn(async move {
                                    tokio::time::sleep(Duration::from_millis(20)).await;
                                    let _ = chunk_tx.send(Bytes::from_static(b"data: {\"token\":\"hello\"}\n\n")).await;
                                    tokio::time::sleep(Duration::from_millis(10)).await;
                                    let _ = chunk_tx.send(Bytes::from_static(b"data: {\"token\":\"load\"}\n\n")).await;
                                    let _ = chunk_tx.send(Bytes::from_static(b"data: {\"token\":\"compass\"}\n\n")).await;
                                    let _ = chunk_tx.send(Bytes::from_static(b"data: [DONE]\n\n")).await;
                                });
                                Ok::<_, Infallible>(
                                    hyper::Response::builder()
                                        .status(http::StatusCode::OK)
                                        .header("content-type", "text/event-stream")
                                        .body(ChanBody(chunk_rx))
                                        .unwrap(),
                                )
                            });
                            let _ = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await;
                        });
                    }
                }
            }
        });
        (port, tx)
    });

    // 1. L1 POST SSE plan (LLM chat completions style)
    let sse_spec = tmp.path().join("sse-spec.json");
    write_json_file(
        &sse_spec,
        &json!({
            "schema": 1,
            "level": "L1",
            "target": {"service": "llm-gateway", "environment": "lab", "revision": "v1"},
            "load": {"iterations_per_second": 4, "duration_seconds": 2, "max_total_requests": 30, "max_concurrency": 4},
            "scenarios": [{
                "name": "chat_stream",
                "protocol": "sse",
                "steps": [{
                    "name": "stream_chunks",
                    "method": "POST",
                    "path": "/v1/chat/completions",
                    "effect": "read",
                    "body": {"model": "demo", "stream": true, "prompt": "hi"},
                    "sse_done_marker": "[DONE]",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "sse_events_min", "equals": 3},
                        {"kind": "body_contains", "equals": "compass"}
                    ]
                }]
            }]
        }),
    );
    let plan_dir = tmp.path().join("sse-plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            sse_spec.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap(),
        ]),
        0
    );
    let run_dir = tmp.path().join("sse-run");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "chat_stream",
            "--base-url",
            &format!("http://127.0.0.1:{port}"),
            "--out",
            run_dir.to_str().unwrap(),
        ]),
        0
    );
    let exec_doc = read_json_file(&run_dir.join("execution.json"));
    assert_eq!(exec_doc["status"], "passed");
    let reqs = exec_doc["summary"]["actual_requests"].as_u64().unwrap();
    assert!(reqs >= 6, "expected >=6 SSE streams, got {reqs}");
    assert_eq!(exec_doc["summary"]["business_failed_requests"], 0);
    let sse_m = &exec_doc["summary"]["sse_metrics"];
    assert_eq!(sse_m["streams_total"].as_u64().unwrap(), reqs);
    assert_eq!(sse_m["streams_completed"].as_u64().unwrap(), reqs);
    assert_eq!(sse_m["events_total"].as_u64().unwrap(), reqs * 3);
    assert!(sse_m["ttft_ms"]["p50"].as_f64().unwrap() >= 10.0);

    // 2. `lc quick --protocol sse` read-only GET probe
    let quick_dir = tmp.path().join("sse-quick");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "quick",
            "--url",
            &format!("http://127.0.0.1:{port}/events"),
            "--protocol",
            "sse",
            "--rate",
            "3",
            "--duration",
            "2",
            "--out",
            quick_dir.to_str().unwrap(),
        ]),
        0
    );
    let qexec = read_json_file(&quick_dir.join("execution.json"));
    assert_eq!(qexec["status"], "passed");
    assert_eq!(qexec["summary"]["business_failed_requests"], 0);
    assert!(
        qexec["summary"]["sse_metrics"]["events_total"]
            .as_u64()
            .unwrap()
            >= 12
    );

    let _ = shutdown_tx.send(());
}

#[test]
fn websocket_native_rustls_wss_rtt_assertions_and_quick_probe_e2e() {
    use futures_util::{SinkExt, StreamExt};
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use std::sync::Arc;
    use tokio_tungstenite::tungstenite::Message;

    let tmp = TempDir::new("ws-native");
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .unwrap();
    let ca_cert_path = tmp.path().join("ws-ca.pem");
    fs::write(&ca_cert_path, certified.cert.pem()).unwrap();
    let cert_der = CertificateDer::from(certified.cert.der().to_vec());
    let key_der =
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certified.key_pair.serialize_der()));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    // Loopback WSS (TLS via rustls) echo server replying with JSON envelope
    let (port, shutdown_tx) = rt.block_on(async move {
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let srv_tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der)
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(srv_tls));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    Ok((stream, _)) = listener.accept() => {
                        let acc = acceptor.clone();
                        tokio::spawn(async move {
                            let Ok(tls_stream) = acc.accept(stream).await else { return };
                            let Ok(mut ws) = tokio_tungstenite::accept_async(tls_stream).await else {
                                return;
                            };
                            while let Some(Ok(msg)) = ws.next().await {
                                match msg {
                                    Message::Text(txt) => {
                                        let reply = format!(
                                            r#"{{"echo":{},"proto":"ws"}}"#,
                                            serde_json::to_string(txt.as_str()).unwrap()
                                        );
                                        if ws.send(Message::Text(reply.into())).await.is_err() {
                                            break;
                                        }
                                    }
                                    Message::Close(_) => break,
                                    _ => {}
                                }
                            }
                        });
                    }
                }
            }
        });
        (port, tx)
    });

    // 1. Plan & run multi-round WSS scenario (`ws_messages: 3`) with `--ca-cert`
    let ws_spec = tmp.path().join("ws-spec.json");
    write_json_file(
        &ws_spec,
        &json!({
            "schema": 1,
            "level": "L1",
            "target": {"service": "realtime-gw", "environment": "lab", "revision": "v1"},
            "load": {"iterations_per_second": 4, "duration_seconds": 2, "max_total_requests": 30, "max_concurrency": 4},
            "scenarios": [{
                "name": "ws_echo",
                "protocol": "websocket",
                "steps": [{
                    "name": "ping_pong",
                    "method": "GET",
                    "path": "/ws/echo",
                    "effect": "read",
                    "body": {"op": "ping"},
                    "ws_messages": 3,
                    "assertions": [
                        {"kind": "status", "equals": 101},
                        {"kind": "json_value", "path": "$.proto", "equals": "ws"}
                    ]
                }]
            }]
        }),
    );
    let plan_dir = tmp.path().join("ws-plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            ws_spec.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap(),
        ]),
        0
    );
    let run_dir = tmp.path().join("ws-run");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "ws_echo",
            "--base-url",
            &format!("wss://127.0.0.1:{port}"),
            "--ca-cert",
            ca_cert_path.to_str().unwrap(),
            "--out",
            run_dir.to_str().unwrap(),
        ]),
        0
    );
    let exec_doc = read_json_file(&run_dir.join("execution.json"));
    assert_eq!(exec_doc["status"], "passed");
    let conns = exec_doc["summary"]["actual_requests"].as_u64().unwrap();
    assert!(conns >= 6, "expected >=6 WS connections, got {conns}");
    assert_eq!(exec_doc["summary"]["business_failed_requests"], 0);
    let wm = &exec_doc["summary"]["websocket_metrics"];
    assert_eq!(wm["connections_total"].as_u64().unwrap(), conns);
    assert_eq!(wm["connections_completed"].as_u64().unwrap(), conns);
    assert_eq!(wm["messages_sent"].as_u64().unwrap(), conns * 3);
    assert_eq!(wm["messages_received"].as_u64().unwrap(), conns * 3);
    assert!(wm["rtt_ms"]["p50"].as_f64().unwrap() >= 0.0);

    // 2. `lc quick --url wss://... --protocol websocket --ca-cert ...`
    let quick_dir = tmp.path().join("ws-quick");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "quick",
            "--url",
            &format!("wss://127.0.0.1:{port}/ws/echo"),
            "--protocol",
            "websocket",
            "--ca-cert",
            ca_cert_path.to_str().unwrap(),
            "--expect-contains",
            "\"proto\":\"ws\"",
            "--rate",
            "3",
            "--duration",
            "2",
            "--out",
            quick_dir.to_str().unwrap(),
        ]),
        0
    );
    let qexec = read_json_file(&quick_dir.join("execution.json"));
    assert_eq!(qexec["status"], "passed");
    assert_eq!(qexec["summary"]["business_failed_requests"], 0);
    assert!(
        qexec["summary"]["websocket_metrics"]["messages_received"]
            .as_u64()
            .unwrap()
            >= 4
    );

    // 3. `lc quick` with positional <URL>, short flags (-p/-r/-d), and no `--out` works purely in terminal
    assert_eq!(
        run_from_args([
            "lc",
            "quick",
            &format!("wss://127.0.0.1:{port}/ws/echo"),
            "-p",
            "websocket",
            "--ca-cert",
            ca_cert_path.to_str().unwrap(),
            "--expect-contains",
            "\"proto\":\"ws\"",
            "-r",
            "2",
            "-d",
            "1",
        ]),
        0
    );

    let _ = shutdown_tx.send(());
}

#[test]
fn cli_run_and_diagnose_surface_exact_sanitized_validation_reasons() {
    use std::process::Command;

    let tmp = TempDir::new("cli-error-details");
    let bin = env!("CARGO_BIN_EXE_lc");

    // 1. `lc run` surfaces exact remote cap field & limit when exceeded (max_concurrency 60 > 50)
    let spec_path = tmp.path().join("remote-cap-spec.json");
    write_json_file(
        &spec_path,
        &json!({
            "schema": 1,
            "target": {"service": "catalog", "environment": "staging", "revision": "rev-1"},
            "load": {
                "iterations_per_second": 20,
                "duration_seconds": 30,
                "max_total_requests": 1000,
                "max_concurrency": 60,
                "retries": 0,
                "redirects": 0
            },
            "scenarios": [{
                "name": "browse",
                "steps": [{
                    "name": "list",
                    "method": "GET",
                    "path": "/api/items",
                    "effect": "read",
                    "assertions": [
                        {"kind": "status", "equals": 200},
                        {"kind": "body_contains", "equals": "ok"}
                    ]
                }]
            }]
        }),
    );
    let plan_dir = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap(),
        ]),
        0
    );

    let run_out = Command::new(bin)
        .args([
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "browse",
            "--base-url",
            "https://staging.example.test",
            "--allow-remote-host",
            "staging.example.test",
            "--max-error-rate",
            "0.05",
            "--max-stale-seconds",
            "10",
            "--out",
            tmp.path().join("run-cap").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(run_out.status.code(), Some(2));
    let run_stderr = String::from_utf8_lossy(&run_out.stderr);
    assert!(
        run_stderr.contains("max_concurrency (60 > 50)"),
        "expected exact remote cap reason in stderr, got: {run_stderr}"
    );

    // 2. `lc diagnose` surfaces exact revision mismatch between execution and prometheus-live deployment.revision
    let exec_path = tmp.path().join("execution.json");
    write_json_file(
        &exec_path,
        &json!({
            "schema": 1,
            "level": "L1",
            "run_id": "run-rev-mismatch",
            "status": "passed",
            "target": {"service": "catalog", "environment": "staging", "revision": "rev-1"},
            "scenario": "browse",
            "started_at": "2026-01-01T00:00:00+00:00",
            "finished_at": "2026-01-01T00:00:30+00:00",
            "load": {
                "iterations_per_second": 10,
                "duration_seconds": 30,
                "iterations": 300,
                "max_total_requests": 500,
                "max_concurrency": 10,
                "request_count": 300,
                "requests_per_iteration": 1,
                "retries": 0,
                "redirects": 0
            },
            "summary": {
                "planned_rps": 10.0,
                "actual_rps": 10.0,
                "steady_rps": 10.0,
                "actual_requests": 300,
                "actual_iterations": 300,
                "dropped_iterations": 0,
                "http_failed_requests": 0,
                "http_success_rate": 1.0,
                "business_failed_requests": 0,
                "business_request_success_rate": 1.0,
                "business_failed_iterations": 0,
                "business_iteration_success_rate": 1.0,
                "vu_peak": 1,
                "latency_ms": {"p50": 5.0, "p95": 10.0, "p99": 12.0, "max": 15.0, "observed": 300}
            }
        }),
    );
    let svc_path = tmp.path().join("summary.json");
    write_json_file(
        &svc_path,
        &json!({
            "schema": 1,
            "level": "L0",
            "source": "prometheus-live",
            "target": {"service": "catalog", "environment": "staging", "revision": "history"},
            "deployment": {"revision": "1", "desired": 1, "ready": 1, "available": 1},
            "replicas": [{"id": "P01"}],
            "service": {}
        }),
    );

    let diag_out = Command::new(bin)
        .args([
            "diagnose",
            "--execution",
            exec_path.to_str().unwrap(),
            "--service",
            svc_path.to_str().unwrap(),
            "--out",
            tmp.path().join("diag-rev").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(diag_out.status.code(), Some(2));
    let diag_stderr = String::from_utf8_lossy(&diag_out.stderr);
    assert!(
        diag_stderr.contains("deployment.revision=\"1\"")
            && diag_stderr.contains("execution target revision (\"rev-1\")"),
        "expected exact revision mismatch in stderr, got: {diag_stderr}"
    );
}

#[test]
fn l2_lifecycle_probes_cleanup_and_residue_respect_custom_ca_cert() {
    use http_body_util::Full;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use std::convert::Infallible;
    use std::sync::Arc;

    let tmp = TempDir::new("l2-custom-ca");
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .unwrap();
    let ca_cert_path = tmp.path().join("l2-ca.pem");
    fs::write(&ca_cert_path, certified.cert.pem()).unwrap();
    let cert_der = CertificateDer::from(certified.cert.der().to_vec());
    let key_der =
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certified.key_pair.serialize_der()));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    let (port, shutdown_tx) = rt.block_on(async move {
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let srv_tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der)
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(srv_tls));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    Ok((stream, _)) = listener.accept() => {
                        let acc = acceptor.clone();
                        tokio::spawn(async move {
                            let Ok(tls_stream) = acc.accept(stream).await else { return };
                            let io = hyper_util::rt::TokioIo::new(tls_stream);
                            let svc = hyper::service::service_fn(|req: hyper::Request<hyper::body::Incoming>| async move {
                                let method = req.method().as_str().to_string();
                                let path = req.uri().path().to_string();
                                let has_marker = req.headers().contains_key("x-loadcompass-run");
                                let (status, body) = match (method.as_str(), path.as_str()) {
                                    ("POST", "/items") if !has_marker => (403_u16, r#"{"error":"forbidden"}"#),
                                    ("POST", "/items") => (201_u16, r#"{"id":"it-1","ok":true}"#),
                                    ("DELETE", p) if p.starts_with("/items/runs/") => (200_u16, r#"{"deleted":1}"#),
                                    ("GET", p) if p.ends_with("/count") => (200_u16, r#"{"remaining":0}"#),
                                    _ => (404_u16, r#"{"error":"not_found"}"#),
                                };
                                Ok::<_, Infallible>(
                                    hyper::Response::builder()
                                        .status(status)
                                        .header("content-type", "application/json")
                                        .body(Full::new(bytes::Bytes::from_static(body.as_bytes())))
                                        .unwrap(),
                                )
                            });
                            let _ = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await;
                        });
                    }
                }
            }
        });
        (port, tx)
    });

    let spec = tmp.path().join("l2-ca-spec.json");
    write_json_file(
        &spec,
        &json!({
            "schema": 1,
            "level": "L2",
            "target": {"service": "items-api", "environment": "lab", "revision": "v1"},
            "load": {"iterations_per_second": 3, "duration_seconds": 1, "max_total_requests": 20, "max_concurrency": 4, "drain_timeout_seconds": 5},
            "isolation": {
                "marker_header": "X-LoadCompass-Run",
                "dependencies": {
                    "credentials": "isolated",
                    "database": "isolated",
                    "cache": "isolated",
                    "queue": "isolated",
                    "scheduler": "blocked",
                    "external_calls": "mock"
                },
                "misrouting_probe": {"method": "POST", "path": "/items", "body": {"probe": true}, "expect_status": [403]},
                "cleanup": {"method": "DELETE", "path": "/items/runs/{{run_id}}", "expect_status": [200]},
                "residue_check": {"method": "GET", "path": "/items/runs/{{run_id}}/count", "expect_status": 200, "expect_zero_path": "$.remaining"}
            },
            "scenarios": [{
                "name": "write-items",
                "steps": [{
                    "name": "create",
                    "method": "POST",
                    "path": "/items",
                    "effect": "write",
                    "body": {"seq": "{{iter}}"},
                    "assertions": [
                        {"kind": "status", "equals": 201},
                        {"kind": "json_value", "path": "$.ok", "equals": true}
                    ]
                }]
            }]
        }),
    );
    let plan_dir = tmp.path().join("plan");
    assert_eq!(
        run_from_args([
            "lc",
            "plan",
            "--spec",
            spec.to_str().unwrap(),
            "--out",
            plan_dir.to_str().unwrap(),
        ]),
        0
    );
    let run_dir = tmp.path().join("run");
    assert_eq!(
        run_from_args([
            "lc",
            "-q",
            "run",
            "--plan",
            plan_dir.join("plan.json").to_str().unwrap(),
            "--scenario",
            "write-items",
            "--base-url",
            &format!("https://127.0.0.1:{port}"),
            "--ca-cert",
            ca_cert_path.to_str().unwrap(),
            "--out",
            run_dir.to_str().unwrap(),
        ]),
        0
    );
    let exec = read_json_file(&run_dir.join("execution.json"));
    assert_eq!(exec["status"], "passed");
    assert_eq!(exec["l2_lifecycle"]["misrouting_probe"]["passed"], true);
    assert_eq!(exec["l2_lifecycle"]["cleanup"]["passed"], true);
    assert_eq!(exec["l2_lifecycle"]["residue_check"]["passed"], true);
    assert_eq!(exec["l2_lifecycle"]["residue_check"]["remaining"], 0);

    let _ = shutdown_tx.send(());
}
