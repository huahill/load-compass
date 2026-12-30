//! Offline L1, L2, and L3 plan validation, JSON path subset parser, and security review.

use crate::i18n::{self, Lang};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

const RESERVED_KEY_PARTS: [&str; 5] = ["script", "eval", "javascript", "redirect", "url"];
const CREDENTIAL_KEY_PARTS: [&str; 6] = [
    "token",
    "secret",
    "password",
    "authorization",
    "cookie",
    "credential",
];
const CREDENTIAL_HEADER_PARTS: [&str; 12] = [
    "token",
    "secret",
    "password",
    "authorization",
    "cookie",
    "credential",
    "bearer",
    "apikey",
    "api-key",
    "api_key",
    "session",
    "jwt",
];
const FORBIDDEN_HEADERS: [&str; 7] = [
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
    "proxy-connection",
    "proxy-authorization",
];
const ISOLATION_DOMAINS: [&str; 6] = [
    "credentials",
    "database",
    "cache",
    "queue",
    "scheduler",
    "external_calls",
];
const MAX_CONCURRENCY: i64 = 1000;
const MAX_WEIGHT: i64 = 10_000;
const MAX_HEADERS: usize = 16;
const MAX_DRAIN_TIMEOUT: i64 = 300;

#[derive(Debug, Clone)]
pub struct PlanInputError(pub String);

impl fmt::Display for PlanInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PlanInputError {}

pub type Result<T> = std::result::Result<T, PlanInputError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(PlanInputError(msg.into()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathKey {
    Field(String),
    Index(usize),
}

pub fn assertion_keys(path: &str) -> Result<Vec<PathKey>> {
    if !path.starts_with('$') {
        return fail("assertion path must start at the root");
    }
    static STEP_RE: OnceLock<Regex> = OnceLock::new();
    let step_re = STEP_RE.get_or_init(|| Regex::new(r"^(?:\.([\w-]+)|\[([0-9]{1,9})\])").unwrap());
    let mut keys = Vec::new();
    let mut rest = &path[1..];
    while !rest.is_empty() {
        let caps = step_re
            .captures(rest)
            .ok_or_else(|| PlanInputError("unsupported assertion path".into()))?;
        if let Some(m) = caps.get(1) {
            keys.push(PathKey::Field(m.as_str().to_string()));
        } else if let Some(m) = caps.get(2) {
            let idx = m
                .as_str()
                .parse::<usize>()
                .map_err(|_| PlanInputError("unsupported assertion path".into()))?;
            keys.push(PathKey::Index(idx));
        }
        rest = &rest[caps[0].len()..];
    }
    Ok(keys)
}

pub fn extract_json_path<'a>(payload: &'a Value, path: &str) -> Option<&'a Value> {
    let keys = assertion_keys(path).ok()?;
    let mut current = payload;
    for key in keys {
        match key {
            PathKey::Field(f) => current = current.as_object()?.get(&f)?,
            PathKey::Index(i) => current = current.as_array()?.get(i)?,
        }
    }
    Some(current)
}

fn has_scheme(s: &str) -> bool {
    let low = s.trim().to_ascii_lowercase();
    if low.contains("://") {
        return true;
    }
    matches!(
        low.split_once(':').map(|(scheme, _)| scheme),
        Some(
            "http"
                | "https"
                | "javascript"
                | "vbscript"
                | "data"
                | "file"
                | "mailto"
                | "ftp"
                | "ws"
                | "wss"
                | "ssh"
        )
    )
}

fn as_object<'a>(val: Option<&'a Value>, label: &str) -> Result<&'a Map<String, Value>> {
    val.and_then(|v| v.as_object())
        .ok_or_else(|| PlanInputError(format!("{label} must be an object")))
}

fn key_tokens(key: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in key.chars() {
        if ch == '_' || ch == '-' || ch == '.' || ch.is_whitespace() {
            if !cur.is_empty() {
                tokens.push(cur.to_lowercase());
                cur.clear();
            }
        } else if ch.is_uppercase()
            && !cur.is_empty()
            && cur.chars().last().is_some_and(|c| c.is_lowercase())
        {
            tokens.push(cur.to_lowercase());
            cur.clear();
            cur.push(ch);
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur.to_lowercase());
    }
    tokens
}

fn has_reserved_key_part(key: &str) -> bool {
    let tokens = key_tokens(key);
    tokens
        .iter()
        .any(|t| RESERVED_KEY_PARTS.contains(&t.as_str()))
}

fn check_keys(obj: &Map<String, Value>, allowed: &[&str], label: &str) -> Result<()> {
    let set: HashSet<&str> = allowed.iter().copied().collect();
    let mut unknown: Vec<&String> = obj.keys().filter(|k| !set.contains(k.as_str())).collect();
    unknown.sort();
    if let Some(key) = unknown.first() {
        if has_reserved_key_part(key) || key.starts_with('$') {
            return fail(format!("{label} contains a forbidden field"));
        }
        return fail(format!("{label} contains an unknown field"));
    }
    Ok(())
}

fn non_empty_string(val: Option<&Value>, label: &str) -> Result<String> {
    let s = val
        .and_then(|v| v.as_str())
        .ok_or_else(|| PlanInputError(format!("{label} must be a non-empty string")))?;
    if s.trim().is_empty() {
        return fail(format!("{label} must be a non-empty string"));
    }
    if has_scheme(s) {
        return fail(format!("{label} contains an external reference"));
    }
    Ok(s.to_string())
}

fn safe_label(val: Option<&Value>, label: &str) -> Result<String> {
    let text = non_empty_string(val, label)?;
    let low = text.to_lowercase();
    if CREDENTIAL_KEY_PARTS.iter().any(|p| low.contains(p)) {
        return fail(format!("{label} contains sensitive text"));
    }
    Ok(text)
}

fn positive_int(val: Option<&Value>, label: &str, max: Option<i64>) -> Result<i64> {
    let n = val
        .and_then(|v| if v.is_boolean() { None } else { v.as_i64() })
        .ok_or_else(|| PlanInputError(format!("{label} must be a positive integer")))?;
    if n <= 0 {
        return fail(format!("{label} must be a positive integer"));
    }
    if let Some(m) = max {
        if n > m {
            return fail(format!("{label} exceeds the supported maximum"));
        }
    }
    Ok(n)
}

fn non_negative_int(val: Option<&Value>, label: &str) -> Result<i64> {
    let n = val
        .and_then(|v| if v.is_boolean() { None } else { v.as_i64() })
        .ok_or_else(|| PlanInputError(format!("{label} must be a non-negative integer")))?;
    if n < 0 {
        return fail(format!("{label} must be a non-negative integer"));
    }
    Ok(n)
}

fn validate_scalar(val: &Value, label: &str) -> Result<Value> {
    match val {
        Value::Null | Value::Bool(_) => Ok(val.clone()),
        Value::Number(n) => {
            let f = n
                .as_f64()
                .ok_or_else(|| PlanInputError(format!("{label} must be finite")))?;
            if !f.is_finite() {
                return fail(format!("{label} must be finite"));
            }
            Ok(val.clone())
        }
        Value::String(s) => {
            if has_scheme(s) {
                return fail(format!("{label} contains an external reference"));
            }
            Ok(val.clone())
        }
        _ => fail(format!("{label} must be a scalar")),
    }
}

fn pct_decode_once(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn relative_path(val: Option<&Value>, label: &str) -> Result<String> {
    let path = non_empty_string(val, label)?;
    if !path.starts_with('/') || path.starts_with("//") {
        return fail(format!("{label} must be a relative path"));
    }
    let mut decoded = path.clone();
    for _ in 0..3 {
        let next = pct_decode_once(&decoded);
        if next == decoded {
            break;
        }
        decoded = next;
    }
    if decoded.contains('\\') || decoded.split('/').any(|p| p == "..") {
        return fail(format!("{label} contains an unsafe path"));
    }
    if path.contains('?') || path.contains('#') {
        return fail(format!("{label} must keep query and fragment separate"));
    }
    Ok(path)
}

fn header_name_ok(raw: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9-]{0,63}$").unwrap())
        .is_match(raw)
}

fn env_var_ok(raw: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^LC_[A-Z0-9_]{1,60}$").unwrap())
        .is_match(raw)
}

fn extract_var_ok(raw: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]{0,31}$").unwrap())
        .is_match(raw)
}

fn validate_placeholders(
    text: &str,
    label: &str,
    allow_extracted: bool,
    allow_iter: bool,
) -> Result<HashSet<String>> {
    static PH_RE: OnceLock<Regex> = OnceLock::new();
    let re = PH_RE.get_or_init(|| Regex::new(r"\{\{([^{}]+)\}\}").unwrap());
    let mut refs = HashSet::new();
    for caps in re.captures_iter(text) {
        let tok = caps[1].trim();
        if tok == "run_id" {
            continue;
        }
        if matches!(tok, "iter" | "vu" | "trace_id") {
            if !allow_iter {
                return fail(format!("{label} uses an unsupported placeholder"));
            }
            continue;
        }
        if let Some(var) = tok.strip_prefix("extracted.") {
            if allow_extracted && extract_var_ok(var) {
                refs.insert(var.to_string());
                continue;
            }
        }
        if let Some(pool_var) = tok.strip_prefix("pool.") {
            if allow_extracted && extract_var_ok(pool_var) {
                refs.insert(format!("pool.{pool_var}"));
                continue;
            }
        }
        return fail(format!("{label} uses an unsupported placeholder"));
    }
    let stripped = re.replace_all(text, "");
    if stripped.contains("{{") || stripped.contains("}}") {
        return fail(format!("{label} contains malformed placeholder syntax"));
    }
    Ok(refs)
}

fn validate_safe_headers(
    val: &Value,
    label: &str,
    allow_placeholders: bool,
    allow_extracted: bool,
    allow_iter: bool,
) -> Result<BTreeMap<String, String>> {
    let mapping = as_object(Some(val), label)?;
    if mapping.len() > MAX_HEADERS {
        return fail(format!("{label} exceeds the maximum header count"));
    }
    let mut seen_lower = HashSet::new();
    let mut out = BTreeMap::new();
    for (hdr, raw_v) in mapping {
        if !header_name_ok(hdr) {
            return fail(format!("{label} contains an invalid HTTP header name"));
        }
        let low = hdr.to_lowercase();
        if FORBIDDEN_HEADERS.contains(&low.as_str())
            || CREDENTIAL_HEADER_PARTS.iter().any(|p| low.contains(p))
        {
            return fail(format!(
                "{label}.{hdr} is forbidden in static/template headers (use headers_from_env with LC_* for credentials)"
            ));
        }
        if !seen_lower.insert(low) {
            return fail(format!("{label} contains duplicate HTTP header names"));
        }
        let val_s = raw_v
            .as_str()
            .ok_or_else(|| PlanInputError(format!("{label}.{hdr} must be a non-empty string")))?;
        if val_s.is_empty() || val_s.len() > 256 || val_s.chars().any(|c| c.is_control()) {
            return fail(format!("{label}.{hdr} has an invalid header value"));
        }
        let vlow = val_s.to_lowercase();
        if CREDENTIAL_HEADER_PARTS.iter().any(|p| vlow.contains(p)) {
            return fail(format!(
                "{label}.{hdr} contains sensitive text (use headers_from_env with LC_*)"
            ));
        }
        if allow_placeholders {
            validate_placeholders(
                val_s,
                &format!("{label}.{hdr}"),
                allow_extracted,
                allow_iter,
            )?;
        } else if val_s.contains("{{") || val_s.contains("}}") {
            return fail(format!(
                "{label}.{hdr} placeholders are only supported in L2/L3 plans"
            ));
        }
        out.insert(hdr.clone(), val_s.to_string());
    }
    Ok(out)
}

fn validate_headers_from_env(val: &Value, label: &str) -> Result<BTreeMap<String, String>> {
    let mapping = as_object(Some(val), label)?;
    if mapping.len() > MAX_HEADERS {
        return fail(format!("{label} exceeds the maximum header count"));
    }
    let mut seen_lower = HashSet::new();
    let mut out = BTreeMap::new();
    for (hdr, env_v) in mapping {
        if !header_name_ok(hdr) {
            return fail(format!("{label} contains an invalid HTTP header name"));
        }
        let low = hdr.to_lowercase();
        if FORBIDDEN_HEADERS.contains(&low.as_str()) {
            return fail(format!("{label} contains a forbidden HTTP header"));
        }
        if !seen_lower.insert(low) {
            return fail(format!("{label} contains duplicate HTTP header names"));
        }
        let env_s = env_v.as_str().ok_or_else(|| {
            PlanInputError(format!(
                "{label}.{hdr} must reference an LC_* environment variable name"
            ))
        })?;
        if !env_var_ok(env_s) {
            return fail(format!(
                "{label}.{hdr} must reference an LC_* environment variable name"
            ));
        }
        out.insert(hdr.clone(), env_s.to_string());
    }
    Ok(out)
}

fn validate_body_value(val: &Value, label: &str, depth: usize) -> Result<Value> {
    if depth > 5 {
        return fail(format!("{label} exceeds maximum nesting depth"));
    }
    match val {
        Value::Null | Value::Bool(_) | Value::Number(_) => validate_scalar(val, label),
        Value::String(s) => {
            validate_scalar(val, label)?;
            let low = s.to_lowercase();
            if CREDENTIAL_KEY_PARTS.iter().any(|p| low.contains(p)) {
                return fail(format!("{label} contains sensitive text"));
            }
            validate_placeholders(s, label, true, true)?;
            Ok(val.clone())
        }
        Value::Array(arr) => {
            if arr.len() > 64 {
                return fail(format!("{label} exceeds maximum array size"));
            }
            let mut out = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                out.push(validate_body_value(
                    item,
                    &format!("{label}[{i}]"),
                    depth + 1,
                )?);
            }
            Ok(Value::Array(out))
        }
        Value::Object(map) => {
            if map.len() > 64 {
                return fail(format!("{label} exceeds maximum object size"));
            }
            let mut sorted: Vec<(&String, &Value)> = map.iter().collect();
            sorted.sort_by_key(|(k, _)| *k);
            let mut out = Map::new();
            for (k, v) in sorted {
                non_empty_string(Some(&Value::String(k.clone())), &format!("{label} key"))?;
                let low = k.to_lowercase();
                if k.starts_with('$')
                    || has_reserved_key_part(k)
                    || CREDENTIAL_KEY_PARTS.iter().any(|p| low.contains(p))
                {
                    return fail(format!("{label}.{k} contains a forbidden field"));
                }
                out.insert(
                    k.clone(),
                    validate_body_value(v, &format!("{label}.{k}"), depth + 1)?,
                );
            }
            Ok(Value::Object(out))
        }
    }
}

fn validate_query(val: Option<&Value>, label: &str) -> Result<Map<String, Value>> {
    let Some(v) = val else {
        return Ok(Map::new());
    };
    let map = as_object(Some(v), label)?;
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    let mut out = Map::new();
    for k in keys {
        non_empty_string(Some(&Value::String(k.clone())), &format!("{label} key"))?;
        let low = k.to_lowercase();
        if k.starts_with('$')
            || has_reserved_key_part(k)
            || CREDENTIAL_KEY_PARTS.iter().any(|p| low.contains(p))
        {
            return fail(format!("{label}.{k} contains a forbidden field"));
        }
        out.insert(
            k.clone(),
            validate_scalar(&map[k], &format!("{label}.{k}"))?,
        );
    }
    Ok(out)
}

fn validate_assertion(val: &Value, label: &str) -> Result<Value> {
    let map = as_object(Some(val), label)?;
    check_keys(map, &["kind", "equals", "path"], label)?;
    let kind = non_empty_string(map.get("kind"), &format!("{label}.kind"))?;
    if !matches!(
        kind.as_str(),
        "status"
            | "grpc_status"
            | "sse_events_min"
            | "json_type"
            | "json_value"
            | "body_non_empty"
            | "body_contains"
    ) {
        return fail(format!("{label}.kind is unsupported"));
    }
    let eq = map
        .get("equals")
        .ok_or_else(|| PlanInputError(format!("{label}.equals is required")))?;
    if kind == "status" {
        let code = eq
            .as_i64()
            .filter(|_| !eq.is_boolean())
            .ok_or_else(|| PlanInputError(format!("{label}.equals must be an HTTP status")))?;
        if !(100..=599).contains(&code) {
            return fail(format!("{label}.equals must be an HTTP status"));
        }
        return Ok(json!({"kind": kind, "equals": code}));
    }
    if kind == "grpc_status" {
        let code = eq.as_i64().filter(|_| !eq.is_boolean()).ok_or_else(|| {
            PlanInputError(format!("{label}.equals must be a gRPC status code (0-16)"))
        })?;
        if !(0..=16).contains(&code) {
            return fail(format!("{label}.equals must be a gRPC status code (0-16)"));
        }
        return Ok(json!({"kind": kind, "equals": code}));
    }
    if kind == "sse_events_min" {
        let min_ev = eq.as_i64().filter(|_| !eq.is_boolean()).ok_or_else(|| {
            PlanInputError(format!(
                "{label}.equals must be a non-negative integer event count"
            ))
        })?;
        if !(0..=100_000).contains(&min_ev) {
            return fail(format!(
                "{label}.equals must be between 0 and 100000 for sse_events_min"
            ));
        }
        return Ok(json!({"kind": kind, "equals": min_ev}));
    }
    if kind == "body_non_empty" {
        let want = eq
            .as_bool()
            .ok_or_else(|| PlanInputError(format!("{label}.equals must be a boolean")))?;
        return Ok(json!({"kind": kind, "equals": want}));
    }
    if kind == "body_contains" {
        let needle = non_empty_string(Some(eq), &format!("{label}.equals"))?;
        if needle.len() > 128 {
            return fail(format!("{label}.equals is too long"));
        }
        let low = needle.to_lowercase();
        if CREDENTIAL_KEY_PARTS.iter().any(|p| low.contains(p)) {
            return fail(format!("{label}.equals contains sensitive text"));
        }
        return Ok(json!({"kind": kind, "equals": needle}));
    }
    let path = non_empty_string(map.get("path"), &format!("{label}.path"))?;
    assertion_keys(&path)?;
    let low_p = path.to_lowercase();
    if CREDENTIAL_KEY_PARTS.iter().any(|p| low_p.contains(p)) {
        return fail(format!("{label}.path contains sensitive text"));
    }
    let norm_eq = if kind == "json_type" {
        let s = eq
            .as_str()
            .ok_or_else(|| PlanInputError(format!("{label}.equals must be a JSON type")))?;
        if !matches!(
            s,
            "array" | "boolean" | "number" | "null" | "object" | "string"
        ) {
            return fail(format!("{label}.equals must be a JSON type"));
        }
        Value::String(s.to_string())
    } else {
        let sc = validate_scalar(eq, &format!("{label}.equals"))?;
        if let Some(s) = sc.as_str() {
            let low = s.to_lowercase();
            if CREDENTIAL_KEY_PARTS.iter().any(|p| low.contains(p)) {
                return fail(format!("{label}.equals contains sensitive text"));
            }
        }
        sc
    };
    Ok(json!({"kind": kind, "path": path, "equals": norm_eq}))
}

fn validate_status_list(val: Option<&Value>, label: &str, low: i64, high: i64) -> Result<Vec<i64>> {
    let arr = val.and_then(|v| v.as_array()).ok_or_else(|| {
        PlanInputError(format!(
            "{label} must be a non-empty array of HTTP statuses"
        ))
    })?;
    if arr.is_empty() || arr.len() > 5 {
        return fail(format!(
            "{label} must be a non-empty array of HTTP statuses"
        ));
    }
    let mut set = BTreeSet::new();
    for (i, item) in arr.iter().enumerate() {
        let code = item
            .as_i64()
            .filter(|_| !item.is_boolean())
            .ok_or_else(|| {
                PlanInputError(format!(
                    "{label}[{i}] must be an HTTP status in {low}..{high}"
                ))
            })?;
        if !(low..=high).contains(&code) {
            return fail(format!(
                "{label}[{i}] must be an HTTP status in {low}..{high}"
            ));
        }
        set.insert(code);
    }
    Ok(set.into_iter().collect())
}

fn validate_extract(val: &Value, label: &str) -> Result<Map<String, Value>> {
    let map = as_object(Some(val), label)?;
    if map.len() > 16 {
        return fail(format!("{label} exceeds maximum extraction count"));
    }
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    let mut out = Map::new();
    for var in keys {
        if !extract_var_ok(var) {
            return fail(format!(
                "{label} contains an invalid extraction variable name"
            ));
        }
        let low_v = var.to_lowercase();
        if CREDENTIAL_KEY_PARTS.iter().any(|p| low_v.contains(p)) {
            return fail(format!("{label} contains sensitive variable name"));
        }
        let jp = non_empty_string(map.get(var), &format!("{label}.{var}"))?;
        assertion_keys(&jp)?;
        let low_p = jp.to_lowercase();
        if CREDENTIAL_KEY_PARTS.iter().any(|p| low_p.contains(p)) {
            return fail(format!("{label}.{var} contains sensitive path"));
        }
        out.insert(var.clone(), Value::String(jp));
    }
    Ok(out)
}

fn validate_poll(val: &Value, label: &str) -> Result<Value> {
    let map = as_object(Some(val), label)?;
    check_keys(
        map,
        &[
            "method",
            "path",
            "query",
            "interval_ms",
            "timeout_ms",
            "status_path",
            "done_values",
            "failed_values",
            "cancel",
        ],
        label,
    )?;
    let method = match map.get("method") {
        Some(v) => non_empty_string(Some(v), &format!("{label}.method"))?.to_uppercase(),
        None => "GET".to_string(),
    };
    if method != "GET" {
        return fail(format!("{label}.method must be GET"));
    }
    let path = relative_path(map.get("path"), &format!("{label}.path"))?;
    validate_placeholders(&path, &format!("{label}.path"), true, true)?;
    let query = validate_query(map.get("query"), &format!("{label}.query"))?;
    let interval_ms = match map.get("interval_ms") {
        Some(v) => positive_int(Some(v), &format!("{label}.interval_ms"), Some(10_000))?,
        None => 200,
    };
    if interval_ms < 20 {
        return fail(format!("{label}.interval_ms must be at least 20"));
    }
    let timeout_ms = match map.get("timeout_ms") {
        Some(v) => positive_int(Some(v), &format!("{label}.timeout_ms"), Some(120_000))?,
        None => 10_000,
    };
    if timeout_ms < interval_ms {
        return fail(format!("{label}.timeout_ms must be >= interval_ms"));
    }
    let status_path = non_empty_string(map.get("status_path"), &format!("{label}.status_path"))?;
    assertion_keys(&status_path)?;
    let done_arr = map
        .get("done_values")
        .and_then(|v| v.as_array())
        .ok_or_else(|| PlanInputError(format!("{label}.done_values must be a non-empty array")))?;
    if done_arr.is_empty() {
        return fail(format!("{label}.done_values must be a non-empty array"));
    }
    let mut done_values = Vec::new();
    for (i, v) in done_arr.iter().enumerate() {
        done_values.push(validate_scalar(v, &format!("{label}.done_values[{i}]"))?);
    }
    let mut failed_values = Vec::new();
    if let Some(fa) = map.get("failed_values") {
        let arr = fa
            .as_array()
            .ok_or_else(|| PlanInputError(format!("{label}.failed_values must be an array")))?;
        for (i, v) in arr.iter().enumerate() {
            failed_values.push(validate_scalar(v, &format!("{label}.failed_values[{i}]"))?);
        }
    }
    for d in &done_values {
        if failed_values.contains(d) {
            return fail(format!(
                "{label}.done_values and failed_values must be disjoint"
            ));
        }
    }
    let mut out = json!({
        "method": method,
        "path": path,
        "query": query,
        "interval_ms": interval_ms,
        "timeout_ms": timeout_ms,
        "status_path": status_path,
        "done_values": done_values,
        "failed_values": failed_values,
    });
    if let Some(cv) = map.get("cancel").filter(|v| !v.is_null()) {
        let cmap = as_object(Some(cv), &format!("{label}.cancel"))?;
        check_keys(
            cmap,
            &["method", "path", "headers", "body"],
            &format!("{label}.cancel"),
        )?;
        let cm =
            non_empty_string(cmap.get("method"), &format!("{label}.cancel.method"))?.to_uppercase();
        if !matches!(cm.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
            return fail(format!("{label}.cancel.method is unsupported"));
        }
        let cp = relative_path(cmap.get("path"), &format!("{label}.cancel.path"))?;
        validate_placeholders(&cp, &format!("{label}.cancel.path"), true, true)?;
        let mut cobj = json!({"method": cm, "path": cp});
        if let Some(ch) = cmap.get("headers").filter(|v| !v.is_null()) {
            let hdrs =
                validate_safe_headers(ch, &format!("{label}.cancel.headers"), true, true, true)?;
            if !hdrs.is_empty() {
                cobj["headers"] = json!(hdrs);
            }
        }
        if let Some(cb) = cmap.get("body").filter(|v| !v.is_null()) {
            cobj["body"] = validate_body_value(cb, &format!("{label}.cancel.body"), 0)?;
        }
        out["cancel"] = cobj;
    }
    Ok(out)
}

fn validate_isolation(val: &Value, label: &str) -> Result<Value> {
    let map = as_object(Some(val), label)?;
    check_keys(
        map,
        &[
            "marker_header",
            "dependencies",
            "misrouting_probe",
            "cleanup",
            "residue_check",
        ],
        label,
    )?;
    let marker = match map.get("marker_header") {
        Some(v) => non_empty_string(Some(v), &format!("{label}.marker_header"))?,
        None => "X-LoadCompass-Run".to_string(),
    };
    let mlow = marker.to_lowercase();
    if !header_name_ok(&marker)
        || FORBIDDEN_HEADERS.contains(&mlow.as_str())
        || !mlow.starts_with("x-")
    {
        return fail(format!(
            "{label}.marker_header must be a safe X-* HTTP header name"
        ));
    }
    let deps_raw = match map.get("dependencies") {
        Some(v) => as_object(Some(v), &format!("{label}.dependencies"))?.clone(),
        None => Map::new(),
    };
    check_keys(
        &deps_raw,
        &ISOLATION_DOMAINS,
        &format!("{label}.dependencies"),
    )?;
    let mut deps = Map::new();
    let mut keys: Vec<&String> = deps_raw.keys().collect();
    keys.sort();
    for d in keys {
        let mode = deps_raw[d]
            .as_str()
            .ok_or_else(|| PlanInputError(format!("{label}.dependencies.{d} is unsupported")))?;
        if !matches!(mode, "isolated" | "mock" | "blocked" | "shared" | "unknown") {
            return fail(format!("{label}.dependencies.{d} is unsupported"));
        }
        deps.insert(d.clone(), Value::String(mode.to_string()));
    }
    let mut out = json!({"marker_header": marker, "dependencies": deps});

    if let Some(pv) = map.get("misrouting_probe").filter(|v| !v.is_null()) {
        let pmap = as_object(Some(pv), &format!("{label}.misrouting_probe"))?;
        check_keys(
            pmap,
            &[
                "method",
                "path",
                "query",
                "headers",
                "body",
                "expect_status",
            ],
            &format!("{label}.misrouting_probe"),
        )?;
        let pm = non_empty_string(
            pmap.get("method"),
            &format!("{label}.misrouting_probe.method"),
        )?
        .to_uppercase();
        if !matches!(pm.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
            return fail(format!(
                "{label}.misrouting_probe.method must be a write method"
            ));
        }
        let pp = relative_path(pmap.get("path"), &format!("{label}.misrouting_probe.path"))?;
        let pq = validate_query(
            pmap.get("query"),
            &format!("{label}.misrouting_probe.query"),
        )?;
        let pe = validate_status_list(
            pmap.get("expect_status"),
            &format!("{label}.misrouting_probe.expect_status"),
            400,
            499,
        )?;
        let mut pobj = json!({"method": pm, "path": pp, "query": pq, "expect_status": pe});
        if let Some(ph) = pmap.get("headers").filter(|v| !v.is_null()) {
            let hdrs = validate_safe_headers(
                ph,
                &format!("{label}.misrouting_probe.headers"),
                true,
                false,
                false,
            )?;
            if !hdrs.is_empty() {
                pobj["headers"] = json!(hdrs);
            }
        }
        if let Some(pb) = pmap.get("body").filter(|v| !v.is_null()) {
            pobj["body"] = validate_body_value(pb, &format!("{label}.misrouting_probe.body"), 0)?;
        }
        out["misrouting_probe"] = pobj;
    }

    if let Some(cv) = map.get("cleanup").filter(|v| !v.is_null()) {
        let cmap = as_object(Some(cv), &format!("{label}.cleanup"))?;
        check_keys(
            cmap,
            &[
                "method",
                "path",
                "query",
                "headers",
                "body",
                "expect_status",
            ],
            &format!("{label}.cleanup"),
        )?;
        let cm = non_empty_string(cmap.get("method"), &format!("{label}.cleanup.method"))?
            .to_uppercase();
        if !matches!(cm.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
            return fail(format!("{label}.cleanup.method must be a write method"));
        }
        let cp = relative_path(cmap.get("path"), &format!("{label}.cleanup.path"))?;
        validate_placeholders(&cp, &format!("{label}.cleanup.path"), false, false)?;
        let cq = validate_query(cmap.get("query"), &format!("{label}.cleanup.query"))?;
        let def_expect = json!([200, 204]);
        let ce = validate_status_list(
            Some(cmap.get("expect_status").unwrap_or(&def_expect)),
            &format!("{label}.cleanup.expect_status"),
            200,
            299,
        )?;
        let mut cobj = json!({"method": cm, "path": cp, "query": cq, "expect_status": ce});
        if let Some(ch) = cmap.get("headers").filter(|v| !v.is_null()) {
            let hdrs =
                validate_safe_headers(ch, &format!("{label}.cleanup.headers"), true, false, false)?;
            if !hdrs.is_empty() {
                cobj["headers"] = json!(hdrs);
            }
        }
        if let Some(cb) = cmap.get("body").filter(|v| !v.is_null()) {
            cobj["body"] = validate_body_value(cb, &format!("{label}.cleanup.body"), 0)?;
        }
        out["cleanup"] = cobj;
    }

    if let Some(rv) = map.get("residue_check").filter(|v| !v.is_null()) {
        let rmap = as_object(Some(rv), &format!("{label}.residue_check"))?;
        check_keys(
            rmap,
            &[
                "method",
                "path",
                "query",
                "expect_status",
                "expect_zero_path",
            ],
            &format!("{label}.residue_check"),
        )?;
        let rm = match rmap.get("method") {
            Some(v) => {
                non_empty_string(Some(v), &format!("{label}.residue_check.method"))?.to_uppercase()
            }
            None => "GET".to_string(),
        };
        if rm != "GET" {
            return fail(format!("{label}.residue_check.method must be GET"));
        }
        let rp = relative_path(rmap.get("path"), &format!("{label}.residue_check.path"))?;
        validate_placeholders(&rp, &format!("{label}.residue_check.path"), false, false)?;
        let rq = validate_query(rmap.get("query"), &format!("{label}.residue_check.query"))?;
        let rs = match rmap.get("expect_status") {
            Some(v) => v.as_i64().filter(|_| !v.is_boolean()).ok_or_else(|| {
                PlanInputError(format!(
                    "{label}.residue_check.expect_status must be a 2xx HTTP status"
                ))
            })?,
            None => 200,
        };
        if !(200..=299).contains(&rs) {
            return fail(format!(
                "{label}.residue_check.expect_status must be a 2xx HTTP status"
            ));
        }
        let rz = non_empty_string(
            rmap.get("expect_zero_path"),
            &format!("{label}.residue_check.expect_zero_path"),
        )?;
        assertion_keys(&rz)?;
        out["residue_check"] = json!({
            "method": rm,
            "path": rp,
            "query": rq,
            "expect_status": rs,
            "expect_zero_path": rz,
        });
    }

    Ok(out)
}

fn validate_chain(val: &Value, label: &str) -> Result<Value> {
    let map = as_object(Some(val), label)?;
    check_keys(
        map,
        &[
            "correlation_header",
            "services",
            "trace_query",
            "late_callback_probe",
            "environment_diffs",
        ],
        label,
    )?;
    let corr = match map.get("correlation_header") {
        Some(v) => non_empty_string(Some(v), &format!("{label}.correlation_header"))?,
        None => "X-LoadCompass-Trace".to_string(),
    };
    let clow = corr.to_lowercase();
    if !header_name_ok(&corr)
        || FORBIDDEN_HEADERS.contains(&clow.as_str())
        || !clow.starts_with("x-")
    {
        return fail(format!(
            "{label}.correlation_header must be a safe X-* HTTP header name"
        ));
    }
    let raw_svcs = map
        .get("services")
        .and_then(|v| v.as_array())
        .ok_or_else(|| PlanInputError(format!("{label}.services must be a non-empty array")))?;
    if raw_svcs.is_empty() || raw_svcs.len() > 32 {
        return fail(format!("{label}.services must be a non-empty array"));
    }
    let mut seen_names = HashSet::new();
    let mut services = Vec::new();
    for (idx, item) in raw_svcs.iter().enumerate() {
        let slbl = format!("{label}.services[{idx}]");
        let smap = as_object(Some(item), &slbl)?;
        check_keys(smap, &["name", "role", "mode", "revision"], &slbl)?;
        let name = safe_label(smap.get("name"), &format!("{slbl}.name"))?;
        if !seen_names.insert(name.clone()) {
            return fail(format!("{label}.services contains duplicate service names"));
        }
        let role = non_empty_string(smap.get("role"), &format!("{slbl}.role"))?;
        if !matches!(
            role.as_str(),
            "entry" | "service" | "consumer" | "callback" | "storage" | "queue" | "external"
        ) {
            return fail(format!("{slbl}.role is unsupported"));
        }
        let mode = non_empty_string(smap.get("mode"), &format!("{slbl}.mode"))?;
        if !matches!(
            mode.as_str(),
            "real_isolated" | "mock" | "shared" | "unknown"
        ) {
            return fail(format!("{slbl}.mode is unsupported"));
        }
        let revision = match smap.get("revision").filter(|v| !v.is_null()) {
            Some(v) => safe_label(Some(v), &format!("{slbl}.revision"))?,
            None => "unknown".to_string(),
        };
        services.push(json!({"name": name, "role": role, "mode": mode, "revision": revision}));
    }

    let mut out = json!({"correlation_header": corr, "services": services});
    if let Some(tv) = map.get("trace_query").filter(|v| !v.is_null()) {
        let tmap = as_object(Some(tv), &format!("{label}.trace_query"))?;
        check_keys(
            tmap,
            &["method", "path", "query", "expect_status", "items_path"],
            &format!("{label}.trace_query"),
        )?;
        let tm = match tmap.get("method") {
            Some(v) => {
                non_empty_string(Some(v), &format!("{label}.trace_query.method"))?.to_uppercase()
            }
            None => "GET".to_string(),
        };
        if tm != "GET" {
            return fail(format!("{label}.trace_query.method must be GET"));
        }
        let tp = relative_path(tmap.get("path"), &format!("{label}.trace_query.path"))?;
        validate_placeholders(&tp, &format!("{label}.trace_query.path"), false, false)?;
        let tq = validate_query(tmap.get("query"), &format!("{label}.trace_query.query"))?;
        let ts = match tmap.get("expect_status") {
            Some(v) => v.as_i64().filter(|_| !v.is_boolean()).ok_or_else(|| {
                PlanInputError(format!(
                    "{label}.trace_query.expect_status must be a 2xx HTTP status"
                ))
            })?,
            None => 200,
        };
        if !(200..=299).contains(&ts) {
            return fail(format!(
                "{label}.trace_query.expect_status must be a 2xx HTTP status"
            ));
        }
        let ip = match tmap.get("items_path") {
            Some(v) => non_empty_string(Some(v), &format!("{label}.trace_query.items_path"))?,
            None => "$.traces".to_string(),
        };
        assertion_keys(&ip)?;
        out["trace_query"] = json!({
            "method": tm,
            "path": tp,
            "query": tq,
            "expect_status": ts,
            "items_path": ip,
        });
    }
    if let Some(lv) = map.get("late_callback_probe").filter(|v| !v.is_null()) {
        let lmap = as_object(Some(lv), &format!("{label}.late_callback_probe"))?;
        check_keys(
            lmap,
            &["method", "path", "query", "body", "expect_status"],
            &format!("{label}.late_callback_probe"),
        )?;
        let lm = non_empty_string(
            lmap.get("method"),
            &format!("{label}.late_callback_probe.method"),
        )?
        .to_uppercase();
        if !matches!(lm.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
            return fail(format!(
                "{label}.late_callback_probe.method must be a write method"
            ));
        }
        let lp = relative_path(
            lmap.get("path"),
            &format!("{label}.late_callback_probe.path"),
        )?;
        let lq = validate_query(
            lmap.get("query"),
            &format!("{label}.late_callback_probe.query"),
        )?;
        let le = validate_status_list(
            lmap.get("expect_status"),
            &format!("{label}.late_callback_probe.expect_status"),
            400,
            499,
        )?;
        let mut lobj = json!({"method": lm, "path": lp, "query": lq, "expect_status": le});
        if let Some(lb) = lmap.get("body").filter(|v| !v.is_null()) {
            lobj["body"] =
                validate_body_value(lb, &format!("{label}.late_callback_probe.body"), 0)?;
        }
        out["late_callback_probe"] = lobj;
    }

    let mut diffs = Vec::new();
    if let Some(dv) = map.get("environment_diffs") {
        let arr = dv
            .as_array()
            .ok_or_else(|| PlanInputError(format!("{label}.environment_diffs must be an array")))?;
        if arr.len() > 16 {
            return fail(format!("{label}.environment_diffs must be an array"));
        }
        for (i, item) in arr.iter().enumerate() {
            let text = safe_label(Some(item), &format!("{label}.environment_diffs[{i}]"))?;
            if text.len() > 200 {
                return fail(format!("{label}.environment_diffs[{i}] is too long"));
            }
            diffs.push(text.trim().to_string());
        }
    }
    out["environment_diffs"] = json!(diffs);
    Ok(out)
}

fn validate_protocol(val: Option<&Value>, label: &str, default_proto: &str) -> Result<String> {
    let raw = match val.filter(|v| !v.is_null()) {
        Some(v) => v.as_str().ok_or_else(|| {
            PlanInputError(format!(
                "{label} must be http1, http2, http3, grpc, sse, or websocket"
            ))
        })?,
        None => default_proto,
    };
    let lower = raw.trim().to_ascii_lowercase();
    if !matches!(
        lower.as_str(),
        "http1" | "http2" | "http3" | "grpc" | "sse" | "websocket"
    ) {
        return fail(format!(
            "{label} must be http1, http2, http3, grpc, sse, or websocket"
        ));
    }
    Ok(lower)
}

fn validate_step(
    val: &Value,
    label: &str,
    selection: &str,
    level: &str,
    default_proto: &str,
) -> Result<Value> {
    let map = as_object(Some(val), label)?;
    check_keys(
        map,
        &[
            "name",
            "protocol",
            "method",
            "path",
            "query",
            "effect",
            "assertions",
            "evidence",
            "weight",
            "headers",
            "headers_from_env",
            "body",
            "body_base64",
            "sse_max_events",
            "sse_done_marker",
            "ws_messages",
            "extract",
            "poll",
        ],
        label,
    )?;
    let protocol = validate_protocol(
        map.get("protocol"),
        &format!("{label}.protocol"),
        default_proto,
    )?;
    let is_grpc = protocol == "grpc";
    let is_sse = protocol == "sse";
    let is_ws = protocol == "websocket";
    let is_write_lvl = matches!(level, "L2" | "L3");
    if !is_grpc && map.get("body_base64").filter(|v| !v.is_null()).is_some() {
        return fail(format!(
            "{label}.body_base64 is only supported when protocol is grpc"
        ));
    }
    if !is_sse
        && (map.get("sse_max_events").filter(|v| !v.is_null()).is_some()
            || map
                .get("sse_done_marker")
                .filter(|v| !v.is_null())
                .is_some())
    {
        return fail(format!(
            "{label}.sse_max_events/sse_done_marker are only supported when protocol is sse"
        ));
    }
    if !is_ws && map.get("ws_messages").filter(|v| !v.is_null()).is_some() {
        return fail(format!(
            "{label}.ws_messages is only supported when protocol is websocket"
        ));
    }
    if is_grpc
        && map.get("body").filter(|v| !v.is_null()).is_some()
        && map.get("body_base64").filter(|v| !v.is_null()).is_some()
    {
        return fail(format!("{label} cannot specify both body and body_base64"));
    }
    if !is_write_lvl {
        for f in ["extract", "poll"] {
            if map.get(f).filter(|v| !v.is_null()).is_some() {
                return fail(format!("{label}.{f} is only supported in L2/L3 plans"));
            }
        }
        if !is_grpc && !is_sse && !is_ws && map.get("body").filter(|v| !v.is_null()).is_some() {
            return fail(format!("{label}.body is only supported in L2/L3 plans"));
        }
    }
    let name = safe_label(map.get("name"), &format!("{label}.name"))?;
    let method = non_empty_string(map.get("method"), &format!("{label}.method"))?.to_uppercase();
    let path = relative_path(map.get("path"), &format!("{label}.path"))?;
    if is_grpc && !crate::grpc::validate_grpc_path(&path) {
        return fail(format!(
            "{label}.path must use canonical gRPC /<Service>/<Method> format"
        ));
    }
    if is_write_lvl {
        validate_placeholders(&path, &format!("{label}.path"), true, true)?;
    }
    let query = validate_query(map.get("query"), &format!("{label}.query"))?;
    let effect = non_empty_string(map.get("effect"), &format!("{label}.effect"))?;
    if !matches!(effect.as_str(), "read" | "write" | "unknown" | "async") {
        return fail(format!("{label}.effect is unsupported"));
    }
    let raw_assertions = match map.get("assertions") {
        Some(v) => v
            .as_array()
            .ok_or_else(|| PlanInputError(format!("{label}.assertions must be an array")))?
            .clone(),
        None => Vec::new(),
    };
    let mut assertions = Vec::with_capacity(raw_assertions.len());
    for (i, a) in raw_assertions.iter().enumerate() {
        assertions.push(validate_assertion(a, &format!("{label}.assertions[{i}]"))?);
    }
    let evidence = match map.get("evidence") {
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| PlanInputError(format!("{label}.evidence is unsupported")))?;
            if !matches!(s, "verified" | "unverified") {
                return fail(format!("{label}.evidence is unsupported"));
            }
            s.to_string()
        }
        None => "verified".to_string(),
    };

    let weight = if selection == "weighted" {
        Some(positive_int(
            map.get("weight"),
            &format!("{label}.weight"),
            Some(MAX_WEIGHT),
        )?)
    } else if map.get("weight").filter(|v| !v.is_null()).is_some() {
        return fail(format!(
            "{label}.weight is only supported when scenario selection is weighted"
        ));
    } else {
        None
    };

    let safe_headers = match map.get("headers").filter(|v| !v.is_null()) {
        Some(v) => validate_safe_headers(
            v,
            &format!("{label}.headers"),
            is_write_lvl,
            is_write_lvl,
            is_write_lvl,
        )?,
        None => BTreeMap::new(),
    };
    let headers = match map.get("headers_from_env").filter(|v| !v.is_null()) {
        Some(v) => validate_headers_from_env(v, &format!("{label}.headers_from_env"))?,
        None => BTreeMap::new(),
    };

    let mut out = json!({
        "name": name,
        "method": method,
        "path": path,
        "query": query,
        "effect": effect,
        "assertions": assertions,
        "evidence": evidence,
    });
    if protocol != "http1" {
        out["protocol"] = json!(protocol);
    }
    if let Some(w) = weight {
        out["weight"] = json!(w);
    }
    if !safe_headers.is_empty() {
        out["headers"] = json!(safe_headers);
    }
    if !headers.is_empty() {
        out["headers_from_env"] = json!(headers);
    }
    if is_write_lvl || is_grpc || is_sse || is_ws {
        if let Some(b) = map.get("body").filter(|v| !v.is_null()) {
            out["body"] = validate_body_value(b, &format!("{label}.body"), 0)?;
        }
    }
    if is_ws {
        if let Some(wm) = map.get("ws_messages").filter(|v| !v.is_null()) {
            let n = positive_int(Some(wm), &format!("{label}.ws_messages"), Some(1_000))?;
            out["ws_messages"] = json!(n);
        }
    }
    if is_sse {
        if let Some(mv) = map.get("sse_max_events").filter(|v| !v.is_null()) {
            let n = positive_int(Some(mv), &format!("{label}.sse_max_events"), Some(10_000))?;
            out["sse_max_events"] = json!(n);
        }
        if let Some(dm) = map.get("sse_done_marker").filter(|v| !v.is_null()) {
            let s = non_empty_string(Some(dm), &format!("{label}.sse_done_marker"))?;
            if s.len() > 64 {
                return fail(format!("{label}.sse_done_marker is too long"));
            }
            out["sse_done_marker"] = json!(s);
        }
    }
    if is_grpc {
        if let Some(b64) = map.get("body_base64").filter(|v| !v.is_null()) {
            let s = b64.as_str().ok_or_else(|| {
                PlanInputError(format!("{label}.body_base64 must be a base64 string"))
            })?;
            crate::grpc::decode_base64(s)
                .map_err(|e| PlanInputError(format!("{label}.body_base64: {e}")))?;
            out["body_base64"] = json!(s.trim());
        }
    }
    if is_write_lvl {
        if let Some(e) = map.get("extract").filter(|v| !v.is_null()) {
            out["extract"] = Value::Object(validate_extract(e, &format!("{label}.extract"))?);
        }
        if let Some(p) = map.get("poll").filter(|v| !v.is_null()) {
            out["poll"] = validate_poll(p, &format!("{label}.poll"))?;
        }
    }
    Ok(out)
}

pub fn validate_spec_doc(spec: &Value) -> Result<Value> {
    let doc = as_object(Some(spec), "plan")?;
    check_keys(
        doc,
        &[
            "schema",
            "level",
            "target",
            "load",
            "scenarios",
            "isolation",
            "chain",
        ],
        "plan",
    )?;
    if doc.get("schema").and_then(|v| v.as_i64()) != Some(1) {
        return fail("plan.schema must be 1");
    }
    let level = match doc.get("level") {
        Some(v) => v
            .as_str()
            .ok_or_else(|| PlanInputError("plan.level must be L1, L2, or L3".into()))?,
        None => "L1",
    };
    if !matches!(level, "L1" | "L2" | "L3") {
        return fail("plan.level must be L1, L2, or L3");
    }
    let is_write_lvl = matches!(level, "L2" | "L3");
    if !is_write_lvl && doc.get("isolation").filter(|v| !v.is_null()).is_some() {
        return fail("plan.isolation is only supported in L2/L3 plans");
    }
    if level != "L3" && doc.get("chain").filter(|v| !v.is_null()).is_some() {
        return fail("plan.chain is only supported in L3 plans");
    }

    let target_raw = as_object(doc.get("target"), "plan.target")?;
    check_keys(
        target_raw,
        &["service", "environment", "revision"],
        "plan.target",
    )?;
    let mut target = Map::new();
    let mut tkeys: Vec<&String> = target_raw.keys().collect();
    tkeys.sort();
    for k in tkeys {
        let s = safe_label(target_raw.get(k), &format!("plan.target.{k}"))?;
        target.insert(k.clone(), Value::String(s));
    }

    let load_raw = as_object(doc.get("load"), "plan.load")?;
    check_keys(
        load_raw,
        &[
            "iterations_per_second",
            "duration_seconds",
            "max_total_requests",
            "max_concurrency",
            "max_concurrency_auto",
            "warmup",
            "retries",
            "redirects",
            "drain_timeout_seconds",
        ],
        "plan.load",
    )?;
    if !is_write_lvl
        && load_raw
            .get("drain_timeout_seconds")
            .filter(|v| !v.is_null())
            .is_some()
    {
        return fail("plan.load.drain_timeout_seconds is only supported in L2/L3 plans");
    }
    let ips = positive_int(
        load_raw.get("iterations_per_second"),
        "plan.load.iterations_per_second",
        None,
    )?;
    let dur = positive_int(
        load_raw.get("duration_seconds"),
        "plan.load.duration_seconds",
        None,
    )?;
    let max_tot = positive_int(
        load_raw.get("max_total_requests"),
        "plan.load.max_total_requests",
        None,
    )?;
    let warmup = match load_raw.get("warmup").filter(|v| !v.is_null()) {
        Some(v) => v
            .as_bool()
            .ok_or_else(|| PlanInputError("plan.load.warmup must be a boolean".into()))?,
        None => false,
    };
    let explicit_auto_flag = match load_raw
        .get("max_concurrency_auto")
        .filter(|v| !v.is_null())
    {
        Some(v) => v.as_bool().ok_or_else(|| {
            PlanInputError("plan.load.max_concurrency_auto must be a boolean".into())
        })?,
        None => false,
    };
    let explicit_max_conc = match load_raw.get("max_concurrency").filter(|v| !v.is_null()) {
        Some(v) => Some(positive_int(
            Some(v),
            "plan.load.max_concurrency",
            Some(MAX_CONCURRENCY),
        )?),
        None => None,
    };
    let retries = match load_raw.get("retries") {
        Some(v) => non_negative_int(Some(v), "plan.load.retries")?,
        None => 0,
    };
    let redirects = match load_raw.get("redirects") {
        Some(v) => non_negative_int(Some(v), "plan.load.redirects")?,
        None => 0,
    };
    let mut load = json!({
        "duration_seconds": dur,
        "iterations_per_second": ips,
        "max_total_requests": max_tot,
        "redirects": redirects,
        "retries": retries,
    });
    if warmup {
        load["warmup"] = json!(true);
    }
    if is_write_lvl {
        let drain = match load_raw.get("drain_timeout_seconds") {
            Some(v) => positive_int(
                Some(v),
                "plan.load.drain_timeout_seconds",
                Some(MAX_DRAIN_TIMEOUT),
            )?,
            None => 30,
        };
        load["drain_timeout_seconds"] = json!(drain);
    }

    let raw_scenarios = doc
        .get("scenarios")
        .and_then(|v| v.as_array())
        .ok_or_else(|| PlanInputError("plan.scenarios must be a non-empty array".into()))?;
    if raw_scenarios.is_empty() {
        return fail("plan.scenarios must be a non-empty array");
    }
    let mut scenarios = Vec::with_capacity(raw_scenarios.len());
    for (idx, sv) in raw_scenarios.iter().enumerate() {
        let slbl = format!("plan.scenarios[{idx}]");
        let smap = as_object(Some(sv), &slbl)?;
        check_keys(
            smap,
            &[
                "name",
                "protocol",
                "steps",
                "workloads",
                "phases",
                "selection",
                "headers_from_env",
            ],
            &slbl,
        )?;
        let sname = safe_label(smap.get("name"), &format!("{slbl}.name"))?;
        let sproto = validate_protocol(smap.get("protocol"), &format!("{slbl}.protocol"), "http1")?;
        let shdrs = match smap.get("headers_from_env").filter(|v| !v.is_null()) {
            Some(v) => validate_headers_from_env(v, &format!("{slbl}.headers_from_env"))?,
            None => BTreeMap::new(),
        };
        let has_steps = smap.get("steps").filter(|v| !v.is_null()).is_some();
        let has_workloads = smap.get("workloads").filter(|v| !v.is_null()).is_some();
        let has_phases = smap.get("phases").filter(|v| !v.is_null()).is_some();
        let mode_count =
            usize::from(has_steps) + usize::from(has_workloads) + usize::from(has_phases);
        if mode_count != 1 {
            return fail(format!(
                "{slbl} must specify exactly one of steps, workloads, or phases"
            ));
        }
        if has_phases && warmup {
            return fail(format!(
                "{slbl}: plan.load.warmup is not supported with stateful phases"
            ));
        }

        let mut sobj = json!({"name": sname});
        if sproto != "http1" {
            sobj["protocol"] = json!(sproto);
        }
        if !shdrs.is_empty() {
            sobj["headers_from_env"] = json!(shdrs);
        }

        if has_steps {
            let selection = match smap.get("selection") {
                Some(v) => v
                    .as_str()
                    .ok_or_else(|| PlanInputError(format!("{slbl}.selection is unsupported")))?,
                None => "sequence",
            };
            if !matches!(selection, "sequence" | "weighted") {
                return fail(format!("{slbl}.selection is unsupported"));
            }
            let raw_steps = smap
                .get("steps")
                .and_then(|v| v.as_array())
                .ok_or_else(|| PlanInputError(format!("{slbl}.steps must be a non-empty array")))?;
            if raw_steps.is_empty() {
                return fail(format!("{slbl}.steps must be a non-empty array"));
            }
            let mut steps = Vec::with_capacity(raw_steps.len());
            let mut step_names = HashSet::new();
            for (i, st) in raw_steps.iter().enumerate() {
                let norm =
                    validate_step(st, &format!("{slbl}.steps[{i}]"), selection, level, &sproto)?;
                if selection == "weighted" {
                    let n = norm["name"].as_str().unwrap_or("").to_string();
                    if !step_names.insert(n) {
                        return fail(format!(
                            "{slbl}.steps must have unique names in weighted mode"
                        ));
                    }
                }
                steps.push(norm);
            }
            sobj["steps"] = json!(steps);
            if selection != "sequence" {
                sobj["selection"] = json!(selection);
            }
        } else if has_workloads {
            if smap.get("selection").filter(|v| !v.is_null()).is_some() {
                return fail(format!(
                    "{slbl}.selection must be declared on each workload when using workloads"
                ));
            }
            let raw_wls = smap
                .get("workloads")
                .and_then(|v| v.as_array())
                .ok_or_else(|| {
                    PlanInputError(format!("{slbl}.workloads must be a non-empty array"))
                })?;
            if raw_wls.is_empty() || raw_wls.len() > 16 {
                return fail(format!(
                    "{slbl}.workloads must contain between 1 and 16 workloads"
                ));
            }
            let mut wl_names = HashSet::new();
            let mut workloads = Vec::with_capacity(raw_wls.len());
            for (wi, wv) in raw_wls.iter().enumerate() {
                let wlbl = format!("{slbl}.workloads[{wi}]");
                let wmap = as_object(Some(wv), &wlbl)?;
                check_keys(
                    wmap,
                    &[
                        "name",
                        "iterations_per_second",
                        "duration_seconds",
                        "max_concurrency",
                        "selection",
                        "headers_from_env",
                        "steps",
                    ],
                    &wlbl,
                )?;
                let wname = safe_label(wmap.get("name"), &format!("{wlbl}.name"))?;
                if !wl_names.insert(wname.clone()) {
                    return fail(format!(
                        "{slbl}.workloads contains duplicate workload names"
                    ));
                }
                let w_ips = positive_int(
                    wmap.get("iterations_per_second"),
                    &format!("{wlbl}.iterations_per_second"),
                    None,
                )?;
                let w_dur = match wmap.get("duration_seconds").filter(|v| !v.is_null()) {
                    Some(v) => positive_int(Some(v), &format!("{wlbl}.duration_seconds"), None)?,
                    None => dur,
                };
                let w_conc = match wmap.get("max_concurrency").filter(|v| !v.is_null()) {
                    Some(v) => Some(positive_int(
                        Some(v),
                        &format!("{wlbl}.max_concurrency"),
                        Some(MAX_CONCURRENCY),
                    )?),
                    None => None,
                };
                let w_sel = match wmap.get("selection") {
                    Some(v) => v.as_str().ok_or_else(|| {
                        PlanInputError(format!("{wlbl}.selection is unsupported"))
                    })?,
                    None => "sequence",
                };
                if !matches!(w_sel, "sequence" | "weighted") {
                    return fail(format!("{wlbl}.selection is unsupported"));
                }
                let w_hdrs = match wmap.get("headers_from_env").filter(|v| !v.is_null()) {
                    Some(v) => validate_headers_from_env(v, &format!("{wlbl}.headers_from_env"))?,
                    None => BTreeMap::new(),
                };
                let raw_steps = wmap
                    .get("steps")
                    .and_then(|v| v.as_array())
                    .ok_or_else(|| {
                        PlanInputError(format!("{wlbl}.steps must be a non-empty array"))
                    })?;
                if raw_steps.is_empty() {
                    return fail(format!("{wlbl}.steps must be a non-empty array"));
                }
                let mut w_steps = Vec::with_capacity(raw_steps.len());
                let mut w_step_names = HashSet::new();
                for (i, st) in raw_steps.iter().enumerate() {
                    let norm =
                        validate_step(st, &format!("{wlbl}.steps[{i}]"), w_sel, level, &sproto)?;
                    if w_sel == "weighted" {
                        let n = norm["name"].as_str().unwrap_or("").to_string();
                        if !w_step_names.insert(n) {
                            return fail(format!(
                                "{wlbl}.steps must have unique names in weighted mode"
                            ));
                        }
                    }
                    w_steps.push(norm);
                }
                let mut wobj = json!({
                    "name": wname,
                    "iterations_per_second": w_ips,
                    "duration_seconds": w_dur,
                    "steps": w_steps,
                });
                if let Some(c) = w_conc {
                    wobj["max_concurrency"] = json!(c);
                }
                if w_sel != "sequence" {
                    wobj["selection"] = json!(w_sel);
                }
                if !w_hdrs.is_empty() {
                    wobj["headers_from_env"] = json!(w_hdrs);
                }
                workloads.push(wobj);
            }
            sobj["workloads"] = json!(workloads);
        } else {
            if !is_write_lvl {
                return fail(format!("{slbl}.phases is only supported in L2/L3 plans"));
            }
            if smap.get("selection").filter(|v| !v.is_null()).is_some() {
                return fail(format!(
                    "{slbl}.selection must be declared on each phase when using phases"
                ));
            }
            let raw_phases = smap
                .get("phases")
                .and_then(|v| v.as_array())
                .ok_or_else(|| {
                    PlanInputError(format!("{slbl}.phases must be a non-empty array"))
                })?;
            if raw_phases.is_empty() || raw_phases.len() > 16 {
                return fail(format!(
                    "{slbl}.phases must contain between 1 and 16 phases"
                ));
            }
            let mut phase_names = HashSet::new();
            let mut exported_pools: HashSet<String> = HashSet::new();
            let mut phases = Vec::with_capacity(raw_phases.len());
            for (pi, pv) in raw_phases.iter().enumerate() {
                let plbl = format!("{slbl}.phases[{pi}]");
                let pmap = as_object(Some(pv), &plbl)?;
                check_keys(
                    pmap,
                    &[
                        "name",
                        "iterations_per_second",
                        "duration_seconds",
                        "count",
                        "max_concurrency",
                        "selection",
                        "headers_from_env",
                        "steps",
                        "export_pool",
                        "from_pool",
                    ],
                    &plbl,
                )?;
                let pname = safe_label(pmap.get("name"), &format!("{plbl}.name"))?;
                if !phase_names.insert(pname.clone()) {
                    return fail(format!("{slbl}.phases contains duplicate phase names"));
                }
                let p_ips = match pmap.get("iterations_per_second").filter(|v| !v.is_null()) {
                    Some(v) => {
                        positive_int(Some(v), &format!("{plbl}.iterations_per_second"), None)?
                    }
                    None => ips,
                };
                let p_dur = match pmap.get("duration_seconds").filter(|v| !v.is_null()) {
                    Some(v) => Some(positive_int(
                        Some(v),
                        &format!("{plbl}.duration_seconds"),
                        None,
                    )?),
                    None => None,
                };
                let p_count = match pmap.get("count").filter(|v| !v.is_null()) {
                    Some(v) => Some(positive_int(Some(v), &format!("{plbl}.count"), None)?),
                    None => None,
                };
                let p_conc = match pmap.get("max_concurrency").filter(|v| !v.is_null()) {
                    Some(v) => Some(positive_int(
                        Some(v),
                        &format!("{plbl}.max_concurrency"),
                        Some(MAX_CONCURRENCY),
                    )?),
                    None => None,
                };
                let p_sel = match pmap.get("selection") {
                    Some(v) => v.as_str().ok_or_else(|| {
                        PlanInputError(format!("{plbl}.selection is unsupported"))
                    })?,
                    None => "sequence",
                };
                if !matches!(p_sel, "sequence" | "weighted") {
                    return fail(format!("{plbl}.selection is unsupported"));
                }
                let p_hdrs = match pmap.get("headers_from_env").filter(|v| !v.is_null()) {
                    Some(v) => validate_headers_from_env(v, &format!("{plbl}.headers_from_env"))?,
                    None => BTreeMap::new(),
                };
                let from_pool = match pmap.get("from_pool").filter(|v| !v.is_null()) {
                    Some(v) => {
                        let pool_name = safe_label(Some(v), &format!("{plbl}.from_pool"))?;
                        if !extract_var_ok(&pool_name) || !exported_pools.contains(&pool_name) {
                            return fail(format!(
                                "{plbl}.from_pool must reference a pool exported by an earlier phase"
                            ));
                        }
                        Some(pool_name)
                    }
                    None => None,
                };
                let raw_steps = pmap
                    .get("steps")
                    .and_then(|v| v.as_array())
                    .ok_or_else(|| {
                        PlanInputError(format!("{plbl}.steps must be a non-empty array"))
                    })?;
                if raw_steps.is_empty() {
                    return fail(format!("{plbl}.steps must be a non-empty array"));
                }
                let mut p_steps = Vec::with_capacity(raw_steps.len());
                let mut p_step_names = HashSet::new();
                let mut phase_extracts = HashSet::new();
                for (i, st) in raw_steps.iter().enumerate() {
                    let norm =
                        validate_step(st, &format!("{plbl}.steps[{i}]"), p_sel, level, &sproto)?;
                    if p_sel == "weighted" {
                        let n = norm["name"].as_str().unwrap_or("").to_string();
                        if !p_step_names.insert(n) {
                            return fail(format!(
                                "{plbl}.steps must have unique names in weighted mode"
                            ));
                        }
                    }
                    if let Some(ext) = norm.get("extract").and_then(|v| v.as_object()) {
                        for k in ext.keys() {
                            phase_extracts.insert(k.clone());
                        }
                    }
                    // Verify any {{pool.X}} references in path/poll.path match from_pool
                    let path_refs = validate_placeholders(
                        norm["path"].as_str().unwrap_or(""),
                        &format!("{plbl}.steps[{i}].path"),
                        true,
                        true,
                    )?;
                    for r in path_refs {
                        if let Some(pname_ref) = r.strip_prefix("pool.") {
                            if from_pool.as_deref() != Some(pname_ref) {
                                return fail(format!(
                                    "{plbl}.steps[{i}] references {{{{pool.{pname_ref}}}}} without matching from_pool"
                                ));
                            }
                        }
                    }
                    p_steps.push(norm);
                }
                let export_pool = match pmap.get("export_pool").filter(|v| !v.is_null()) {
                    Some(v) => {
                        let emap = as_object(Some(v), &format!("{plbl}.export_pool"))?;
                        check_keys(
                            emap,
                            &["pool", "from_extract"],
                            &format!("{plbl}.export_pool"),
                        )?;
                        let pool_name =
                            safe_label(emap.get("pool"), &format!("{plbl}.export_pool.pool"))?;
                        let from_ext = safe_label(
                            emap.get("from_extract"),
                            &format!("{plbl}.export_pool.from_extract"),
                        )?;
                        if !extract_var_ok(&pool_name) || !extract_var_ok(&from_ext) {
                            return fail(format!(
                                "{plbl}.export_pool names must be valid identifiers"
                            ));
                        }
                        if !phase_extracts.contains(&from_ext) {
                            return fail(format!(
                                "{plbl}.export_pool.from_extract must match a step extract key in the same phase"
                            ));
                        }
                        exported_pools.insert(pool_name.clone());
                        Some(json!({"pool": pool_name, "from_extract": from_ext}))
                    }
                    None => None,
                };

                let mut pobj = json!({
                    "name": pname,
                    "iterations_per_second": p_ips,
                    "steps": p_steps,
                });
                if let Some(d) = p_dur {
                    pobj["duration_seconds"] = json!(d);
                }
                if let Some(c) = p_count {
                    pobj["count"] = json!(c);
                }
                if let Some(c) = p_conc {
                    pobj["max_concurrency"] = json!(c);
                }
                if p_sel != "sequence" {
                    pobj["selection"] = json!(p_sel);
                }
                if !p_hdrs.is_empty() {
                    pobj["headers_from_env"] = json!(p_hdrs);
                }
                if let Some(fp) = from_pool {
                    pobj["from_pool"] = json!(fp);
                }
                if let Some(ep) = export_pool {
                    pobj["export_pool"] = ep;
                }
                phases.push(pobj);
            }
            sobj["phases"] = json!(phases);
        }
        scenarios.push(sobj);
    }

    let max_poll_timeout_ms: i64 = scenarios
        .iter()
        .flat_map(|sc| {
            let direct = sc["steps"].as_array().into_iter().flatten();
            let wls = sc["workloads"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|w| w["steps"].as_array().into_iter().flatten());
            let phs = sc["phases"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|p| p["steps"].as_array().into_iter().flatten());
            direct.chain(wls).chain(phs)
        })
        .filter_map(|st| st.pointer("/poll/timeout_ms").and_then(|v| v.as_i64()))
        .max()
        .unwrap_or(0);
    let (max_conc, max_conc_auto) = match explicit_max_conc {
        Some(v) => (v, explicit_auto_flag),
        None => {
            let (auto_cap, min_floor, computed) = if max_poll_timeout_ms > 0 {
                let expected_sec = (max_poll_timeout_ms as f64 / 1000.0).clamp(5.0, 30.0);
                (
                    MAX_CONCURRENCY.min(100),
                    32,
                    ((ips as f64) * expected_sec).ceil() as i64,
                )
            } else {
                (MAX_CONCURRENCY.min(50), 20, ips.saturating_mul(5))
            };
            (computed.clamp(min_floor, auto_cap), true)
        }
    };
    load["max_concurrency"] = json!(max_conc);
    if max_conc_auto {
        load["max_concurrency_auto"] = json!(true);
    }

    let mut out = json!({
        "schema": 1,
        "target": target,
        "load": load,
        "scenarios": scenarios,
    });
    if is_write_lvl {
        out["level"] = json!(level);
        if let Some(iv) = doc.get("isolation").filter(|v| !v.is_null()) {
            out["isolation"] = validate_isolation(iv, "plan.isolation")?;
        }
    }
    if level == "L3" {
        if let Some(cv) = doc.get("chain").filter(|v| !v.is_null()) {
            out["chain"] = validate_chain(cv, "plan.chain")?;
        }
    }
    Ok(out)
}

pub fn load_spec(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path)
        .map_err(|_| PlanInputError("unable to read local plan JSON".into()))?;
    let raw: Value = serde_json::from_str(&text)
        .map_err(|_| PlanInputError("unable to read local plan JSON".into()))?;
    validate_spec_doc(&raw)
}

pub fn review_plan(spec: &Value) -> Result<Value> {
    let doc = validate_spec_doc(spec)?;
    let level = doc.get("level").and_then(|v| v.as_str()).unwrap_or("L1");
    let is_write_lvl = matches!(level, "L2" | "L3");
    let target = doc["target"].as_object().unwrap();
    let load = doc["load"].as_object().unwrap();

    let mut target_findings: Vec<String> = Vec::new();
    for (code, key) in [
        ("TARGET_SERVICE_MISSING", "service"),
        ("TARGET_ENVIRONMENT_MISSING", "environment"),
        ("TARGET_REVISION_MISSING", "revision"),
    ] {
        if target
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .is_empty()
        {
            target_findings.push(code.into());
        }
    }
    let mut control_findings: Vec<String> = Vec::new();
    if load["retries"].as_i64().unwrap_or(0) != 0 {
        control_findings.push("RETRIES_MUST_BE_ZERO".into());
    }
    if load["redirects"].as_i64().unwrap_or(0) != 0 {
        control_findings.push("REDIRECTS_MUST_BE_ZERO".into());
    }

    let mut iso_blocking: Vec<String> = Vec::new();
    let mut iso_notices: Vec<String> = Vec::new();
    if is_write_lvl {
        match doc.get("isolation").and_then(|v| v.as_object()) {
            None => {
                for code in [
                    "ISOLATION_BOUNDARY_UNVERIFIED",
                    "MISROUTING_PROBE_MISSING",
                    "CLEANUP_CONTRACT_MISSING",
                    "RESIDUE_CHECK_MISSING",
                ] {
                    iso_blocking.push(code.into());
                }
            }
            Some(iso) => {
                let deps = iso.get("dependencies").and_then(|v| v.as_object());
                let bad_dom = ISOLATION_DOMAINS.iter().any(|d| {
                    !matches!(
                        deps.and_then(|m| m.get(*d)).and_then(|v| v.as_str()),
                        Some("isolated" | "mock" | "blocked")
                    )
                });
                if bad_dom {
                    iso_blocking.push("ISOLATION_BOUNDARY_UNVERIFIED".into());
                }
                if ISOLATION_DOMAINS
                    .iter()
                    .any(|d| deps.and_then(|m| m.get(*d)).and_then(|v| v.as_str()) == Some("mock"))
                {
                    iso_notices.push("ISOLATION_CONTAINS_MOCK".into());
                }
                if !iso.contains_key("misrouting_probe") {
                    iso_blocking.push("MISROUTING_PROBE_MISSING".into());
                }
                if !iso.contains_key("cleanup") {
                    iso_blocking.push("CLEANUP_CONTRACT_MISSING".into());
                }
                if !iso.contains_key("residue_check") {
                    iso_blocking.push("RESIDUE_CHECK_MISSING".into());
                }
            }
        }
    }
    if level == "L3" {
        match doc.get("chain").and_then(|v| v.as_object()) {
            None => {
                iso_blocking.push("CHAIN_TOPOLOGY_MISSING".into());
                iso_blocking.push("CHAIN_TRACE_CONTRACT_MISSING".into());
            }
            Some(chain) => {
                let svcs = chain.get("services").and_then(|v| v.as_array());
                let has_shared = svcs
                    .map(|a| {
                        a.iter()
                            .any(|s| matches!(s["mode"].as_str(), Some("shared" | "unknown")))
                    })
                    .unwrap_or(false);
                if has_shared {
                    iso_blocking.push("CHAIN_SHARED_SERVICE_BLOCKED".into());
                }
                let real_cnt = svcs
                    .map(|a| {
                        a.iter()
                            .filter(|s| s["mode"].as_str() == Some("real_isolated"))
                            .count()
                    })
                    .unwrap_or(0);
                if real_cnt < 2 {
                    iso_blocking.push("CHAIN_INSUFFICIENT_REAL_SERVICES".into());
                }
                if svcs
                    .map(|a| a.iter().any(|s| s["mode"].as_str() == Some("mock")))
                    .unwrap_or(false)
                {
                    iso_notices.push("CHAIN_CONTAINS_MOCK".into());
                }
                if !chain.contains_key("trace_query") {
                    iso_blocking.push("CHAIN_TRACE_CONTRACT_MISSING".into());
                }
                let diffs_empty = chain
                    .get("environment_diffs")
                    .and_then(|v| v.as_array())
                    .map(|a| a.is_empty())
                    .unwrap_or(true);
                if diffs_empty {
                    iso_notices.push("ENVIRONMENT_DIFFS_UNDECLARED".into());
                }
            }
        }
    }

    let ips = load["iterations_per_second"].as_i64().unwrap_or(0);
    let dur = load["duration_seconds"].as_i64().unwrap_or(0);
    let iterations = ips * dur;
    let max_tot = load["max_total_requests"].as_i64().unwrap_or(0);

    let mut all_findings: BTreeSet<String> = BTreeSet::new();
    for f in target_findings
        .iter()
        .chain(&control_findings)
        .chain(&iso_blocking)
        .chain(&iso_notices)
    {
        all_findings.insert(f.clone());
    }

    let review_steps = |steps: &[Value],
                        from_pool: Option<&str>,
                        blocking: &mut BTreeSet<String>,
                        findings: &mut BTreeSet<String>|
     -> Result<i64> {
        let mut avail_extracts: HashSet<String> = HashSet::new();
        if let Some(fp) = from_pool {
            avail_extracts.insert(format!("pool.{fp}"));
        }
        let mut max_poll_ms = 0_i64;
        for st in steps {
            let method = st["method"].as_str().unwrap_or("");
            let proto = st["protocol"].as_str().unwrap_or("http1");
            let method_ok = if proto == "grpc" {
                method == "POST"
            } else if proto == "sse" {
                matches!(method, "GET" | "POST")
            } else if proto == "websocket" {
                method == "GET"
            } else if is_write_lvl {
                matches!(method, "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE")
            } else {
                matches!(method, "GET" | "HEAD")
            };
            if !method_ok {
                blocking.insert("METHOD_NOT_ALLOWED".into());
            }
            let eff = st["effect"].as_str().unwrap_or("");
            if level == "L1" {
                if eff != "read" {
                    blocking.insert("SIDE_EFFECT_NOT_READ".into());
                }
            } else if !matches!(eff, "read" | "write" | "async") {
                blocking.insert("SIDE_EFFECT_UNKNOWN".into());
            }
            let kinds: HashSet<&str> = st["assertions"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x["kind"].as_str()).collect())
                .unwrap_or_default();
            if !kinds.contains("status") {
                blocking.insert("STATUS_ASSERTION_MISSING".into());
            }
            if !kinds.iter().any(|k| *k != "status") {
                blocking.insert("BUSINESS_ASSERTION_MISSING".into());
            }
            if st["evidence"].as_str() == Some("unverified") {
                findings.insert("EVIDENCE_UNVERIFIED".into());
            }
            if is_write_lvl {
                if let Some(ext) = st.get("extract").and_then(|v| v.as_object()) {
                    for k in ext.keys() {
                        avail_extracts.insert(k.clone());
                    }
                }
                if eff == "async" {
                    match st.get("poll").and_then(|v| v.as_object()) {
                        None => {
                            blocking.insert("ASYNC_TERMINAL_CONTRACT_MISSING".into());
                        }
                        Some(poll) => {
                            let ppath = poll.get("path").and_then(|v| v.as_str()).unwrap_or("");
                            let needed = validate_placeholders(ppath, "poll.path", true, true)?;
                            if !needed.is_subset(&avail_extracts) {
                                blocking.insert("ASYNC_TERMINAL_CONTRACT_MISSING".into());
                            }
                            max_poll_ms = max_poll_ms
                                .max(poll.get("timeout_ms").and_then(|v| v.as_i64()).unwrap_or(0));
                        }
                    }
                }
            }
        }
        Ok(max_poll_ms)
    };

    let mut out_scenarios = Vec::new();
    for sc in doc["scenarios"].as_array().unwrap() {
        let mut findings: BTreeSet<String> = iso_notices.iter().cloned().collect();
        let mut blocking: BTreeSet<String> = BTreeSet::new();
        for f in target_findings
            .iter()
            .chain(&control_findings)
            .chain(&iso_blocking)
        {
            blocking.insert(f.clone());
        }

        let (sc_iterations, rpi, req_count, sc_poll_ms, selection) = if let Some(steps) =
            sc.get("steps").and_then(|v| v.as_array())
        {
            let sc_poll_ms = review_steps(steps, None, &mut blocking, &mut findings)?;
            let selection = sc
                .get("selection")
                .and_then(|v| v.as_str())
                .unwrap_or("sequence");
            let rpi = if selection == "weighted" {
                1_i64
            } else {
                steps.len() as i64
            };
            (
                iterations,
                rpi,
                iterations * rpi,
                sc_poll_ms,
                Some(selection),
            )
        } else if let Some(wls) = sc.get("workloads").and_then(|v| v.as_array()) {
            let mut tot_iters = 0_i64;
            let mut tot_reqs = 0_i64;
            let mut max_poll = 0_i64;
            for wl in wls {
                let steps = wl["steps"].as_array().unwrap();
                max_poll = max_poll.max(review_steps(steps, None, &mut blocking, &mut findings)?);
                let w_ips = wl["iterations_per_second"].as_i64().unwrap_or(1);
                let w_dur = wl["duration_seconds"].as_i64().unwrap_or(dur);
                let w_sel = wl
                    .get("selection")
                    .and_then(|v| v.as_str())
                    .unwrap_or("sequence");
                let w_rpi = if w_sel == "weighted" {
                    1_i64
                } else {
                    steps.len() as i64
                };
                let w_iters = w_ips.saturating_mul(w_dur);
                tot_iters = tot_iters.saturating_add(w_iters);
                tot_reqs = tot_reqs.saturating_add(w_iters.saturating_mul(w_rpi));
            }
            let eff_rpi = if tot_iters > 0 {
                (tot_reqs / tot_iters).max(1)
            } else {
                1
            };
            (tot_iters, eff_rpi, tot_reqs, max_poll, None)
        } else {
            let phases = sc["phases"].as_array().unwrap();
            let mut tot_iters = 0_i64;
            let mut tot_reqs = 0_i64;
            let mut max_poll = 0_i64;
            let mut pool_counts: HashMap<String, i64> = HashMap::new();
            for ph in phases {
                let steps = ph["steps"].as_array().unwrap();
                let fp = ph.get("from_pool").and_then(|v| v.as_str());
                max_poll = max_poll.max(review_steps(steps, fp, &mut blocking, &mut findings)?);
                let p_ips = ph["iterations_per_second"].as_i64().unwrap_or(ips);
                let p_dur = ph["duration_seconds"].as_i64().unwrap_or(dur);
                let p_iters = if let Some(c) = ph.get("count").and_then(|v| v.as_i64()) {
                    c
                } else if let Some(pool_name) = fp {
                    *pool_counts.get(pool_name).unwrap_or(&(p_ips * p_dur))
                } else {
                    p_ips.saturating_mul(p_dur)
                };
                if let Some(ep_name) = ph
                    .get("export_pool")
                    .and_then(|v| v.get("pool"))
                    .and_then(|v| v.as_str())
                {
                    pool_counts.insert(ep_name.to_string(), p_iters);
                }
                let p_sel = ph
                    .get("selection")
                    .and_then(|v| v.as_str())
                    .unwrap_or("sequence");
                let p_rpi = if p_sel == "weighted" {
                    1_i64
                } else {
                    steps.len() as i64
                };
                tot_iters = tot_iters.saturating_add(p_iters);
                tot_reqs = tot_reqs.saturating_add(p_iters.saturating_mul(p_rpi));
            }
            let eff_rpi = if tot_iters > 0 {
                (tot_reqs / tot_iters).max(1)
            } else {
                1
            };
            (tot_iters, eff_rpi, tot_reqs, max_poll, None)
        };

        if req_count > max_tot {
            blocking.insert("REQUEST_BUDGET_EXCEEDED".into());
        }
        let max_conc = load["max_concurrency"].as_i64().unwrap_or(0);
        let max_conc_auto = load
            .get("max_concurrency_auto")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if is_write_lvl && !max_conc_auto && sc_poll_ms > 0 {
            let min_safe = (ips.saturating_mul(8)).min(500);
            if max_conc > 0 && max_conc < min_safe {
                findings.insert("MAX_CONCURRENCY_MAY_CAP_ASYNC".into());
            }
        }
        for b in &blocking {
            findings.insert(b.clone());
        }
        for f in &findings {
            all_findings.insert(f.clone());
        }
        let status = if !blocking.is_empty() {
            "blocked"
        } else if findings.contains("EVIDENCE_UNVERIFIED") {
            "review"
        } else {
            "ready"
        };
        let mut sout = json!({
            "name": sc["name"],
            "status": status,
            "iterations": sc_iterations,
            "requests_per_iteration": rpi,
            "request_count": req_count,
            "blocking_findings": blocking.into_iter().collect::<Vec<_>>(),
            "findings": findings.into_iter().collect::<Vec<_>>(),
        });
        if let Some(st) = sc.get("steps") {
            sout["steps"] = st.clone();
        }
        if let Some(wl) = sc.get("workloads") {
            sout["workloads"] = wl.clone();
        }
        if let Some(ph) = sc.get("phases") {
            sout["phases"] = ph.clone();
        }
        if let Some(sel) = selection {
            if sel != "sequence" {
                sout["selection"] = json!(sel);
            }
        }
        if let Some(h) = sc.get("headers_from_env") {
            sout["headers_from_env"] = h.clone();
        }
        out_scenarios.push(sout);
    }

    let overall = if out_scenarios
        .iter()
        .any(|s| !s["blocking_findings"].as_array().unwrap().is_empty())
    {
        "blocked"
    } else if out_scenarios.iter().any(|s| {
        s["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str() == Some("EVIDENCE_UNVERIFIED"))
    }) {
        "review"
    } else {
        "ready"
    };

    let mut load_out = doc["load"].clone();
    load_out["iterations"] = json!(iterations);

    let mut out = json!({
        "schema": 1,
        "status": overall,
        "target": doc["target"],
        "load": load_out,
        "scenarios": out_scenarios,
        "findings": all_findings.into_iter().collect::<Vec<_>>(),
    });
    if is_write_lvl {
        out["level"] = json!(level);
        if let Some(iso) = doc.get("isolation") {
            out["isolation"] = iso.clone();
        }
    }
    if level == "L3" {
        if let Some(ch) = doc.get("chain") {
            out["chain"] = ch.clone();
        }
    }
    Ok(out)
}

pub fn review_markdown(review: &Value) -> String {
    review_markdown_lang(review, Lang::En)
}

pub fn review_markdown_lang(review: &Value, lang: Lang) -> String {
    let level = review.get("level").and_then(|v| v.as_str()).unwrap_or("L1");
    let target = &review["target"];
    let load = &review["load"];
    let mut lines = vec![
        i18n::plan_review_title(level, lang),
        String::new(),
        format!("status: {}", review["status"].as_str().unwrap_or("")),
        format!("level: {level}"),
        format!(
            "target: {} / {} / {}",
            target
                .get("service")
                .and_then(|v| v.as_str())
                .unwrap_or("?"),
            target
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("?"),
            target
                .get("revision")
                .and_then(|v| v.as_str())
                .unwrap_or("?"),
        ),
        String::new(),
        i18n::plan_load_heading(lang).into(),
        String::new(),
        format!("- iterations_per_second: {}", load["iterations_per_second"]),
        format!("- duration_seconds: {}", load["duration_seconds"]),
        format!("- iterations: {}", load["iterations"]),
        format!("- max_total_requests: {}", load["max_total_requests"]),
        if load.get("max_concurrency_auto").and_then(|v| v.as_bool()) == Some(true) {
            format!(
                "- max_concurrency: {} (auto-sized)",
                load["max_concurrency"]
            )
        } else {
            format!("- max_concurrency: {}", load["max_concurrency"])
        },
    ];
    if let Some(drain) = load.get("drain_timeout_seconds") {
        lines.push(format!("- drain_timeout_seconds: {drain}"));
    }
    if let Some(iso) = review.get("isolation").and_then(|v| v.as_object()) {
        lines.push(String::new());
        lines.push(i18n::plan_isolation_heading(level, lang));
        lines.push(String::new());
        lines.push(format!(
            "- marker_header: {}",
            iso.get("marker_header")
                .and_then(|v| v.as_str())
                .unwrap_or("")
        ));
        if let Some(deps) = iso.get("dependencies").and_then(|v| v.as_object()) {
            let mut items: Vec<String> = deps
                .iter()
                .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or("")))
                .collect();
            items.sort();
            lines.push(format!("- dependencies: {}", items.join(", ")));
        }
    }
    if let Some(ch) = review.get("chain").and_then(|v| v.as_object()) {
        lines.push(String::new());
        lines.push(i18n::plan_chain_heading(lang).into());
        lines.push(String::new());
        lines.push(format!(
            "- correlation_header: {}",
            ch.get("correlation_header")
                .and_then(|v| v.as_str())
                .unwrap_or("")
        ));
        for svc in ch
            .get("services")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            lines.push(format!(
                "- service `{}` ({}): mode={}, rev={}",
                svc["name"].as_str().unwrap_or(""),
                svc["role"].as_str().unwrap_or(""),
                svc["mode"].as_str().unwrap_or(""),
                svc["revision"].as_str().unwrap_or(""),
            ));
        }
        if let Some(diffs) = ch.get("environment_diffs").and_then(|v| v.as_array()) {
            let ds: Vec<&str> = diffs.iter().filter_map(|v| v.as_str()).collect();
            if !ds.is_empty() {
                lines.push(format!(
                    "- environment_diffs: {}",
                    ds.join(i18n::clause_sep(lang))
                ));
            }
        }
    }
    lines.push(String::new());
    lines.push("## Findings".into());
    lines.push(String::new());
    let f_list = review["findings"].as_array().cloned().unwrap_or_default();
    if f_list.is_empty() {
        lines.push("- NONE".into());
    } else {
        for f in f_list {
            lines.push(format!("- {}", f.as_str().unwrap_or("")));
        }
    }
    lines.push(String::new());
    lines.push(i18n::plan_scenarios_heading(lang).into());
    lines.push(String::new());
    for sc in review["scenarios"].as_array().into_iter().flatten() {
        lines.push(format!("### {}", sc["name"].as_str().unwrap_or("")));
        lines.push(String::new());
        lines.push(format!("- status: {}", sc["status"].as_str().unwrap_or("")));
        if let Some(sel) = sc.get("selection").and_then(|v| v.as_str()) {
            lines.push(format!("- selection: {sel}"));
        }
        let mut envs: BTreeSet<String> = BTreeSet::new();
        if let Some(h) = sc.get("headers_from_env").and_then(|v| v.as_object()) {
            for v in h.values().filter_map(|x| x.as_str()) {
                envs.insert(v.to_string());
            }
        }
        for st in sc["steps"].as_array().into_iter().flatten() {
            if let Some(h) = st.get("headers_from_env").and_then(|v| v.as_object()) {
                for v in h.values().filter_map(|x| x.as_str()) {
                    envs.insert(v.to_string());
                }
            }
        }
        if !envs.is_empty() {
            lines.push(format!(
                "- runtime_header_envs: {}",
                envs.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        lines.push(format!("- iterations: {}", sc["iterations"]));
        lines.push(format!(
            "- requests_per_iteration: {}",
            sc["requests_per_iteration"]
        ));
        lines.push(format!("- request_count: {}", sc["request_count"]));
        let bf: Vec<&str> = sc["blocking_findings"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        let ff: Vec<&str> = sc["findings"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        lines.push(format!(
            "- blocking_findings: {}",
            if bf.is_empty() {
                "NONE".into()
            } else {
                bf.join(", ")
            }
        ));
        lines.push(format!(
            "- findings: {}",
            if ff.is_empty() {
                "NONE".into()
            } else {
                ff.join(", ")
            }
        ));
        lines.push(String::new());
    }
    lines.join("\n")
}
