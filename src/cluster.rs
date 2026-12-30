//! L0 read-only Kubernetes collection via fixed kubectl GET --raw paths.

use crate::observations::{
    identifier, parse_snapshot, quantity, require, validate_config, InputError, RawData, Result,
};
use crate::prometheus::collect_range;
use chrono::Utc;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use url::form_urlencoded;

#[derive(Debug, Clone)]
pub struct CollectArgs {
    pub kubeconfig: PathBuf,
    pub context: Option<String>,
    pub environment: String,
    pub namespace: String,
    pub deployment: Option<String>,
    pub container: Option<String>,
    pub days: Option<i64>,
    pub minutes: Option<i64>,
    pub step_seconds: Option<i64>,
    pub diagnostics: bool,
    pub prom_namespace: Option<String>,
    pub prom_service: Option<String>,
    pub cluster: Option<String>,
    pub service: Option<String>,
    pub qps_counter: Option<String>,
    pub backlog_gauge: Option<String>,
    pub signal_profiles: Vec<PathBuf>,
}

pub fn preflight(args: &CollectArgs) -> Result<()> {
    require(
        args.kubeconfig.is_file(),
        "specify an existing trusted kubeconfig file",
    )?;
    identifier(&args.namespace)?;
    for v in [
        &args.deployment,
        &args.container,
        &args.prom_namespace,
        &args.prom_service,
        &args.service,
    ]
    .into_iter()
    .flatten()
    {
        identifier(v)?;
    }
    static ALIAS_RE: OnceLock<Regex> = OnceLock::new();
    let alias_re = ALIAS_RE.get_or_init(|| {
        Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,126}$").expect("valid alias regex")
    });
    require(
        alias_re.is_match(&args.environment),
        "invalid environment or cluster alias",
    )?;
    if let Some(cl) = &args.cluster {
        require(
            alias_re.is_match(cl),
            "invalid environment or cluster alias",
        )?;
    }
    if let Some(ctx) = &args.context {
        require(!ctx.trim().is_empty(), "context must not be empty")?;
    }
    for prof_path in &args.signal_profiles {
        crate::signal_profiles::load_signal_profile(prof_path)?;
    }
    require(
        !(args.days.is_some() && args.minutes.is_some()),
        "--days and --minutes cannot be combined",
    )?;
    if args.days.is_none() && args.minutes.is_none() {
        require(
            args.step_seconds.is_none(),
            "--step-seconds can only be used with --minutes",
        )?;
        require(
            args.prom_namespace.is_none()
                && args.prom_service.is_none()
                && args.cluster.is_none()
                && args.service.is_none()
                && args.qps_counter.is_none()
                && args.backlog_gauge.is_none(),
            "specify --days or --minutes when querying Prometheus history",
        )?;
    } else {
        if let Some(days) = args.days {
            require((1..=30).contains(&days), "--days must be between 1 and 30")?;
            require(
                args.step_seconds.is_none(),
                "--step-seconds can only be used with --minutes",
            )?;
        }
        if let Some(minutes) = args.minutes {
            require(
                (2..=120).contains(&minutes),
                "--minutes must be between 2 and 120",
            )?;
            if let Some(step) = args.step_seconds {
                require(
                    (5..=300).contains(&step),
                    "--step-seconds must be between 5 and 300",
                )?;
            }
        }
        static METRIC_RE: OnceLock<Regex> = OnceLock::new();
        let metric_re = METRIC_RE.get_or_init(|| {
            Regex::new(r"^[A-Za-z_:][A-Za-z0-9_:]{0,126}$").expect("valid metric regex")
        });
        for name in [&args.qps_counter, &args.backlog_gauge]
            .into_iter()
            .flatten()
        {
            require(
                args.service.is_some() && metric_re.is_match(name),
                "business metrics require --service and a valid Prometheus metric name",
            )?;
        }
    }
    Ok(())
}

pub fn kubectl_get_raw(args: &CollectArgs, path: &str, label: &str) -> Result<Value> {
    let resolved = args
        .kubeconfig
        .canonicalize()
        .unwrap_or_else(|_| args.kubeconfig.clone());
    let mut cmd = Command::new("kubectl");
    cmd.arg(format!("--kubeconfig={}", resolved.display()))
        .arg("--request-timeout=25s");
    if let Some(ctx) = &args.context {
        cmd.arg(format!("--context={ctx}"));
    }
    cmd.args(["get", "--raw", path])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let output = cmd.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            InputError("kubectl is required for live collection".into())
        } else {
            InputError(format!(
                "{label} query failed; check target, read-only RBAC, and service availability"
            ))
        }
    })?;
    require(
        output.status.success(),
        &format!("{label} query failed; check target, read-only RBAC, and service availability"),
    )?;
    require(
        output.stdout.len() <= 64 * 1024 * 1024,
        &format!("{label} response too large; shorten query range"),
    )?;
    let body: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| InputError(format!("{label} did not return valid JSON")))?;
    let has_continue = body
        .get("metadata")
        .and_then(|m| m.get("continue"))
        .and_then(|v| v.as_str())
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    require(
        body.is_object() && !has_continue,
        &format!("{label} returned paginated/incomplete data"),
    )?;
    Ok(body)
}

fn owned(item: &Value, kind: &str, uids: &HashSet<String>) -> bool {
    item.get("metadata")
        .and_then(|m| m.get("ownerReferences"))
        .and_then(|v| v.as_array())
        .map(|refs| {
            refs.iter().any(|r| {
                r.get("controller").and_then(|v| v.as_bool()) == Some(true)
                    && r.get("kind").and_then(|v| v.as_str()) == Some(kind)
                    && r.get("uid")
                        .and_then(|v| v.as_str())
                        .map(|u| uids.contains(u))
                        .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn workload<F>(args: &CollectArgs, get: &F) -> Result<(Value, Value, Value)>
where
    F: Fn(&CollectArgs, &str, &str) -> Result<Value>,
{
    let ns = &args.namespace;
    let base = format!("/apis/apps/v1/namespaces/{ns}/deployments");
    let dep = if let Some(dname) = &args.deployment {
        get(args, &format!("{base}/{dname}"), "Deployment")?
    } else {
        let list = get(args, &base, "Deployment")?;
        let items = list["items"]
            .as_array()
            .ok_or_else(|| InputError("invalid Deployment response".into()))?;
        require(
            items.len() == 1,
            "unable to uniquely identify Deployment; specify --deployment",
        )?;
        items[0].clone()
    };
    let meta = dep["metadata"]
        .as_object()
        .ok_or_else(|| InputError("Deployment identity mismatch".into()))?;
    let name = identifier(meta.get("name").and_then(|v| v.as_str()).unwrap_or(""))?;
    require(
        dep.get("kind").and_then(|v| v.as_str()) == Some("Deployment")
            && meta.get("namespace").and_then(|v| v.as_str()) == Some(ns.as_str())
            && args
                .deployment
                .as_deref()
                .map(|d| d == name)
                .unwrap_or(true),
        "Deployment identity mismatch",
    )?;
    let spec = &dep["spec"];
    let containers = spec["template"]["spec"]["containers"]
        .as_array()
        .ok_or_else(|| {
            InputError("unable to uniquely identify container; specify --container".into())
        })?;
    let mut candidates: Vec<&Value> = containers
        .iter()
        .filter(|c| {
            args.container
                .as_deref()
                .map(|want| c.get("name").and_then(|v| v.as_str()) == Some(want))
                .unwrap_or(true)
        })
        .collect();
    if args.container.is_none() && candidates.len() > 1 {
        let primary: Vec<&Value> = candidates
            .iter()
            .copied()
            .filter(|c| {
                let cname = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
                !is_known_sidecar_container(cname)
            })
            .collect();
        if primary.len() == 1 {
            candidates = primary;
        }
    }
    require(
        candidates.len() == 1,
        "unable to uniquely identify container; specify --container",
    )?;
    let container = identifier(candidates[0]["name"].as_str().unwrap_or(""))?;

    let status = dep.get("status").and_then(|v| v.as_object());
    let desired = spec.get("replicas").and_then(|v| v.as_i64()).unwrap_or(1);
    let ready = status
        .and_then(|s| s.get("readyReplicas"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let available = status
        .and_then(|s| s.get("availableReplicas"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    require(
        desired >= 0 && ready >= 0 && available >= 0,
        "invalid replica counts",
    )?;
    let revision = meta
        .get("annotations")
        .and_then(|a| a.get("deployment.kubernetes.io/revision"))
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    static REV_RE: OnceLock<Regex> = OnceLock::new();
    let rev_re = REV_RE.get_or_init(|| Regex::new(r"^(?:[0-9]+|unknown)$").expect("regex"));
    require(rev_re.is_match(revision), "invalid Deployment revision")?;

    let mut reqs = serde_json::Map::new();
    let mut lims = serde_json::Map::new();
    for (cat, target) in [("requests", &mut reqs), ("limits", &mut lims)] {
        let res = candidates[0]
            .get("resources")
            .and_then(|r| r.get(cat))
            .and_then(|v| v.as_object());
        for m in ["cpu", "memory"] {
            let val = match res.and_then(|r| r.get(m)).and_then(|v| v.as_str()) {
                Some(raw) => json!(quantity(raw, m == "memory")?),
                None => Value::Null,
            };
            target.insert(m.into(), val);
        }
    }

    let current = json!({
        "collected_at": Utc::now().format("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
        "desired": desired,
        "ready": ready,
        "available": available,
        "revision": revision,
        "requests": reqs,
        "limits": lims,
    });
    let cfg = json!({
        "service": name,
        "environment": args.environment,
        "namespace": ns,
        "container": container,
        "revision": revision,
    });
    Ok((cfg, current, dep))
}

fn live_snapshot<F>(
    args: &CollectArgs,
    cfg: &mut Value,
    current: &mut Value,
    dep: &Value,
    get: &F,
) -> Result<RawData>
where
    F: Fn(&CollectArgs, &str, &str) -> Result<Value>,
{
    let ns = cfg["namespace"].as_str().unwrap_or("").to_string();
    let container = cfg["container"].as_str().unwrap_or("").to_string();
    let labels = dep["spec"]["selector"]["matchLabels"]
        .as_object()
        .ok_or_else(|| {
            InputError("live snapshot requires Deployment matchLabels selector".into())
        })?;
    require(
        !labels.is_empty(),
        "live snapshot requires Deployment matchLabels selector",
    )?;
    let mut pairs: Vec<String> = labels
        .iter()
        .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or("")))
        .collect();
    pairs.sort();
    let sel_query: String = form_urlencoded::Serializer::new(String::new())
        .append_pair("labelSelector", &pairs.join(","))
        .finish();
    let selector = format!("?{sel_query}");

    let dep_uid = dep["metadata"]["uid"].as_str().unwrap_or("").to_string();
    let dep_uids: HashSet<String> = [dep_uid].into_iter().collect();
    let rs = get(
        args,
        &format!("/apis/apps/v1/namespaces/{ns}/replicasets{selector}"),
        "ReplicaSet",
    )?;
    let rs_ids: HashSet<String> = rs["items"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|r| owned(r, "Deployment", &dep_uids))
                .filter_map(|r| r["metadata"]["uid"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    require(
        !rs_ids.is_empty(),
        "no ReplicaSet owned by target Deployment found",
    )?;

    let pod_list = get(
        args,
        &format!("/api/v1/namespaces/{ns}/pods{selector}"),
        "Pod",
    )?;
    type PodInfo = (Option<f64>, Option<f64>, Option<i64>, Option<bool>);
    let mut pods: BTreeMap<String, PodInfo> = BTreeMap::new();
    for item in pod_list["items"].as_array().into_iter().flatten() {
        let meta = &item["metadata"];
        if !owned(item, "ReplicaSet", &rs_ids)
            || meta
                .get("deletionTimestamp")
                .and_then(|v| v.as_str())
                .is_some()
            || item["status"]["phase"].as_str() != Some("Running")
        {
            continue;
        }
        require(
            meta["namespace"].as_str() == Some(ns.as_str()),
            "Pod namespace mismatch",
        )?;
        let c_list: Vec<&Value> = item["spec"]["containers"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|c| c["name"].as_str() == Some(container.as_str()))
                    .collect()
            })
            .unwrap_or_default();
        require(
            c_list.len() == 1,
            "some replicas lack the target container; retry after rollout completes",
        )?;
        let lim_obj = c_list[0].get("resources").and_then(|r| r.get("limits"));
        let cpu_l = match lim_obj.and_then(|l| l.get("cpu")).and_then(|v| v.as_str()) {
            Some(raw) => Some(quantity(raw, false)?),
            None => None,
        };
        let mem_l = match lim_obj
            .and_then(|l| l.get("memory"))
            .and_then(|v| v.as_str())
        {
            Some(raw) => Some(quantity(raw, true)?),
            None => None,
        };
        let c_stat = item["status"]["containerStatuses"]
            .as_array()
            .and_then(|a| {
                a.iter()
                    .find(|s| s["name"].as_str() == Some(container.as_str()))
            });
        let restarts = c_stat
            .and_then(|s| s.get("restartCount"))
            .and_then(|v| v.as_i64());
        let last_oom = c_stat
            .and_then(|s| s.get("lastState"))
            .and_then(|l| l.get("terminated"))
            .and_then(|t| t.as_object())
            .map(|t| t.get("reason").and_then(|v| v.as_str()) == Some("OOMKilled"));
        let pname = identifier(meta["name"].as_str().unwrap_or(""))?;
        pods.insert(pname, (cpu_l, mem_l, restarts, last_oom));
    }
    require(!pods.is_empty(), "no running target Pods found")?;

    let pod_names: Vec<String> = pods.keys().cloned().collect();
    cfg["pods"] = json!(pod_names);
    let cpu_set: HashSet<String> = pods
        .values()
        .map(|v| {
            v.0.map(|x| format!("{x:.9}"))
                .unwrap_or_else(|| "none".into())
        })
        .collect();
    if cpu_set.len() == 1 {
        if let Some(Some(v)) = pods.values().next().map(|x| x.0) {
            if v > 0.0 {
                cfg["cpu_limit_cores"] = json!(v);
            }
        }
    }
    let mem_set: HashSet<String> = pods
        .values()
        .map(|v| {
            v.1.map(|x| format!("{x:.9}"))
                .unwrap_or_else(|| "none".into())
        })
        .collect();
    if mem_set.len() == 1 {
        if let Some(Some(v)) = pods.values().next().map(|x| x.1) {
            if v > 0.0 {
                cfg["memory_limit_mib"] = json!(v);
            }
        }
    }
    validate_config(cfg)?;
    current["restarts"] = json!(pod_names.iter().map(|p| pods[p].2).collect::<Vec<_>>());
    current["last_oom"] = json!(pod_names.iter().map(|p| pods[p].3).collect::<Vec<_>>());

    let payload = get(
        args,
        &format!("/apis/metrics.k8s.io/v1beta1/namespaces/{ns}/pods{selector}"),
        "Metrics API",
    )?;
    let mut data = parse_snapshot(cfg, &payload)?;
    data.source = "kubernetes-live".into();
    Ok(data)
}

pub fn collect_with<F>(args: &CollectArgs, get: F) -> Result<(Value, RawData)>
where
    F: Fn(&CollectArgs, &str, &str) -> Result<Value>,
{
    preflight(args)?;
    let (mut cfg, mut current, dep) = workload(args, &get)?;
    let mut data = if args.days.is_none() && args.minutes.is_none() {
        live_snapshot(args, &mut cfg, &mut current, &dep, &get)?
    } else {
        collect_range(args, &mut cfg, &get)?
    };
    data.deployment = Some(current);
    Ok((cfg, data))
}

pub fn collect(args: &CollectArgs) -> Result<(Value, RawData)> {
    collect_with(args, kubectl_get_raw)
}

#[derive(Debug, Clone)]
pub struct WorkloadMetadata {
    pub deployment: String,
    pub container: String,
    pub replicas: i64,
    pub cpu_limit_cores: Option<f64>,
    pub memory_limit_mib: Option<f64>,
}

pub fn resolve_workload_metadata_with<F>(args: &CollectArgs, get: F) -> Result<WorkloadMetadata>
where
    F: Fn(&CollectArgs, &str, &str) -> Result<Value>,
{
    preflight(args)?;
    let (cfg, current, _dep) = workload(args, &get)?;
    Ok(WorkloadMetadata {
        deployment: cfg["service"].as_str().unwrap_or("").to_string(),
        container: cfg["container"].as_str().unwrap_or("").to_string(),
        replicas: current["desired"].as_i64().unwrap_or(1).max(1),
        cpu_limit_cores: current["limits"]["cpu"].as_f64(),
        memory_limit_mib: current["limits"]["memory"].as_f64(),
    })
}

pub fn resolve_workload_metadata(args: &CollectArgs) -> Result<WorkloadMetadata> {
    resolve_workload_metadata_with(args, kubectl_get_raw)
}

pub(crate) fn is_known_sidecar_container(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "istio-proxy"
            | "envoy"
            | "linkerd-proxy"
            | "fluent-bit"
            | "fluentbit"
            | "filebeat"
            | "promtail"
            | "vector"
            | "otel-collector"
            | "opentelemetry-collector"
            | "cloud-sql-proxy"
            | "misrouting-guard"
            | "cleanup-harness"
            | "nginx"
            | "nginx-proxy"
            | "oauth2-proxy"
            | "kube-rbac-proxy"
    ) || lower.ends_with("-exporter")
        || lower.ends_with("_exporter")
        || lower.ends_with("-proxy")
        || lower.ends_with("-sidecar")
        || lower.ends_with("-guard")
        || lower.ends_with("-agent")
}
