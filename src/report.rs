//! Self-contained offline HTML reports (L0, L1.4-L3 diagnosis, L1.5 comparison).
//! Powered by compile-time Askama templates (`templates/*.html` + `templates/report.css`):
//! zero runtime files, zero JavaScript, zero external fonts/assets, strict CSP, auto-escaped.

use crate::i18n::{self, Lang};
use crate::regression::{fmt_signed_delta, DELTA_KEYS};
use askama::Template;
use chrono::{DateTime, Local, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const BRAND: &str = "LoadCompass";

struct TableCol {
    label: String,
    numeric: bool,
}

struct TableCell {
    text: String,
    numeric: bool,
}

struct L0DepQuotaRow<'a> {
    metric_label: &'a str,
    metric_unit: &'a str,
    request: String,
    limit: String,
}

struct L0DeploymentView<'a> {
    heading: &'a str,
    revision: String,
    summary_line: String,
    collected_at: String,
    template_col: &'a str,
    rows: Vec<L0DepQuotaRow<'a>>,
    detail: String,
}

struct L0MetricCardView<'a> {
    label: &'a str,
    unit: &'a str,
    has_data: bool,
    no_complete_msg: &'a str,
    peak: String,
    peak_lbl: &'a str,
    first_peak_lbl: &'a str,
    peak_at: String,
    chart_svg: String,
    p95: String,
    valid_pts_lbl: &'a str,
    observed: i64,
    expected: i64,
}

struct L0ReplicaRowView {
    cells: Vec<TableCell>,
}

struct L0EndpointRowView {
    method: String,
    uri: String,
    requests: String,
    share: String,
    suggested_weight: String,
}

struct L0EndpointSectionView<'a> {
    heading: &'a str,
    columns: Vec<TableCol>,
    rows: Vec<L0EndpointRowView>,
    note: &'a str,
}

#[derive(Template)]
#[template(path = "l0.html")]
struct L0ReportTemplate<'a> {
    html_lang: &'a str,
    title: String,
    brand: &'a str,
    source_label: String,
    service: String,
    title_suffix: &'a str,
    subline: String,
    caption: String,
    deployment: Option<L0DeploymentView<'a>>,
    gaps_notice: String,
    service_heading: &'a str,
    service_cards: Vec<L0MetricCardView<'a>>,
    service_agg_note: String,
    history_note: String,
    replicas_heading: &'a str,
    columns: Vec<TableCol>,
    replica_rows: Vec<L0ReplicaRowView>,
    limits_note: String,
    endpoints: Option<L0EndpointSectionView<'a>>,
    footer_note: &'a str,
    run_id_label: &'a str,
    run_id: String,
}

struct HeroView<'a> {
    tone: &'a str,
    kicker: String,
    title: String,
    desc_html: String,
    q1: &'a str,
    can_hold_val: String,
    can_hold_tone: &'a str,
    can_hold_desc: String,
    q2: &'a str,
    scale_title: &'a str,
    scale_tone: &'a str,
    scale_desc: String,
    q3: &'a str,
    next_hdr: &'a str,
    next_step: String,
    note_html: String,
}

struct ParamChip {
    key: String,
    value: String,
}

struct TuningCardView<'a> {
    is_hold: bool,
    title: &'a str,
    dir_tone: &'a str,
    dir_label: &'a str,
    summary_html: String,
    target_txt: String,
    knobs: String,
    guardrails_html: String,
}

struct ActionItemView<'a> {
    item_cls: &'a str,
    title: &'a str,
    tag_tone: &'a str,
    tag_label: &'a str,
    desc_html: String,
}

struct CounterexampleRow<'a> {
    code: String,
    sev_tone: &'a str,
    sev_label: &'a str,
    message: String,
}

struct HypothesisItem<'a> {
    label: &'a str,
    confidence: &'a str,
    summary_html: String,
}

#[derive(Template)]
#[template(path = "diagnosis.html")]
struct DiagnosisReportTemplate<'a> {
    html_lang: &'a str,
    title: String,
    brand: &'a str,
    level_label: &'a str,
    verdict_tone: &'a str,
    verdict_label: &'a str,
    service: String,
    scenario: String,
    part1_title: &'a str,
    part2_title: &'a str,
    part3_title: &'a str,
    part4_title: &'a str,
    ctx_env_lbl: &'a str,
    ctx_status_lbl: &'a str,
    ctx_win_lbl: &'a str,
    ctx_load_lbl: &'a str,
    environment: String,
    exec_status: &'a str,
    window_text: String,
    planned_load: String,
    params_heading: &'a str,
    runtime_params: Vec<ParamChip>,
    context_notice_html: String,
    hero: HeroView<'a>,
    kpi_cards_html: String,
    l2_strip_html: String,
    l3_html: String,
    breakdown_html: String,
    error_breakdown_html: String,
    by_step_html: String,
    trace_main_html: String,
    layer_html: String,
    tuning_heading: &'a str,
    tuning_sub: &'a str,
    tuning_target_lbl: &'a str,
    tuning_knobs_lbl: &'a str,
    tuning_guard_lbl: &'a str,
    tuning_cards: Vec<TuningCardView<'a>>,
    retest_heading: &'a str,
    action_card_cls: &'a str,
    priority_actions: Vec<ActionItemView<'a>>,
    followup_summary: String,
    followup_actions: Vec<ActionItemView<'a>>,
    charts_html: String,
    trace_ref_html: String,
    l2_iso_details_html: String,
    appendix_open: bool,
    appendix_summary: String,
    appendix_toggle: &'a str,
    app_ce_h: &'a str,
    app_ce_cols_html: &'a str,
    app_ce_empty_html: &'a str,
    counterexamples: Vec<CounterexampleRow<'a>>,
    gaps_note_html: String,
    app_hyp_h: &'a str,
    app_hyp_empty_html: &'a str,
    hypotheses: Vec<HypothesisItem<'a>>,
    footer_note: &'a str,
    footer_meta: String,
}

struct ParamChangeRow<'a> {
    key: String,
    baseline: String,
    candidate: String,
    status_tone: &'a str,
    status_label: &'a str,
}

struct CompareDeltaRow<'a> {
    label: &'a str,
    baseline: String,
    candidate: String,
    delta: String,
    ratio: String,
    status: String,
    status_tone: &'a str,
}

struct CompareListItem {
    code: String,
    message: String,
}

struct CompareBannerItem {
    code: String,
    dimension: String,
    message: String,
}

struct CompareBannerView<'a> {
    tone: &'a str,
    heading: &'a str,
    items: Vec<CompareBannerItem>,
}

struct ScalingAuditView<'a> {
    heading: &'a str,
    columns: Vec<TableCol>,
    baseline_replicas: i64,
    candidate_replicas: i64,
    replica_ratio: String,
    throughput_gain: String,
    scaling_efficiency: String,
    p95_amplification: String,
    cpu_efficiency_ratio: String,
    signals: Vec<CompareListItem>,
}

struct CompareDimRow<'a> {
    dimension: &'a str,
    status: String,
    status_tone: &'a str,
    baseline: String,
    candidate: String,
    notes: String,
}

struct CompareRetestItem {
    action: String,
    reason: String,
}

#[derive(Template)]
#[template(path = "comparison.html")]
struct ComparisonReportTemplate<'a> {
    html_lang: &'a str,
    title: String,
    brand: &'a str,
    cmp_level: String,
    kind_label: &'a str,
    verdict_tone: &'a str,
    verdict_label: &'a str,
    service: String,
    base_rev: String,
    cand_rev: String,
    subline: String,
    banner: CompareBannerView<'a>,
    caveat_heading: &'a str,
    caveats: Vec<CompareListItem>,
    scaling: Option<ScalingAuditView<'a>>,
    dim_heading: &'a str,
    dim_columns: Vec<TableCol>,
    dim_rows: Vec<CompareDimRow<'a>>,
    param_heading: &'a str,
    param_columns: Vec<TableCol>,
    param_changes: Vec<ParamChangeRow<'a>>,
    delta_heading: &'a str,
    ref_note: &'a str,
    delta_columns: Vec<TableCol>,
    deltas: Vec<CompareDeltaRow<'a>>,
    imp_heading: &'a str,
    imp_empty: &'a str,
    improvements: Vec<CompareListItem>,
    retest_heading: &'a str,
    retest_items: Vec<CompareRetestItem>,
    footer_note: &'a str,
}

const HOP_PALETTE: [&str; 6] = [
    "#d63c3c", "#3b7dd8", "#189b8d", "#d2962c", "#6c5ce7", "#4f6d7a",
];

pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

/// HTML-escape text and safely convert paired inline Markdown backticks (`code`)
/// into `<code>...</code>` elements without allowing any raw HTML.
fn render_inline_code_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut rest = s;
    while let Some(start) = rest.find('`') {
        out.push_str(&escape_html(&rest[..start]));
        let after_start = &rest[start + 1..];
        if let Some(end) = after_start.find('`') {
            let code_seg = &after_start[..end];
            if code_seg.is_empty() {
                out.push_str("``");
            } else {
                out.push_str("<code>");
                out.push_str(&escape_html(code_seg));
                out.push_str("</code>");
            }
            rest = &after_start[end + 1..];
        } else {
            out.push('`');
            rest = after_start;
            break;
        }
    }
    out.push_str(&escape_html(rest));
    out
}

fn compact_operation_label(op: &str) -> String {
    let trimmed = op.trim();
    if let Some((method, path)) = trimmed.split_once(' ') {
        if path.starts_with('/') {
            let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
            if segs.len() > 3 {
                return format!("{method} /{}/.../{}", segs[0], segs[segs.len() - 1]);
            }
        }
    }
    trimmed.to_string()
}

fn compact_bar_label(op: &str, max_chars: usize) -> String {
    let folded = compact_operation_label(op);
    let count = folded.chars().count();
    if count <= max_chars {
        return folded;
    }
    let truncated: String = folded.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{truncated}…")
}

fn compact_top_span_label(top_span: &str) -> String {
    if let Some((head, tail)) = top_span.rsplit_once(" (") {
        let short_head = compact_operation_label(head);
        return format!("{short_head} ({tail}");
    }
    compact_operation_label(top_span)
}

fn fmt_num(value: Option<f64>) -> String {
    let Some(v) = value else {
        return "—".into();
    };
    if v > 0.0 && v < 0.001 {
        return format!("{v:.2e}");
    }
    let neg = v < 0.0;
    let abs_v = v.abs();
    let raw = format!("{abs_v:.3}");
    let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
    let mut parts = trimmed.split('.');
    let int_part = parts.next().unwrap_or("0");
    let frac_part = parts.next();
    let mut with_commas = String::new();
    for (i, ch) in int_part.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            with_commas.push(',');
        }
        with_commas.push(ch);
    }
    let int_fmt: String = with_commas.chars().rev().collect();
    let sign = if neg { "-" } else { "" };
    match frac_part {
        Some(f) if !f.is_empty() => format!("{sign}{int_fmt}.{f}"),
        _ => format!("{sign}{int_fmt}"),
    }
}

fn fmt_val(v: &Value) -> String {
    fmt_num(v.as_f64())
}

/// Human-friendly 1-decimal formatter for latency (ms), MiB, QPS, and call counts in HTML reports.
fn fmt_1dp(value: Option<f64>) -> String {
    let Some(v) = value else {
        return "—".into();
    };
    if v.abs() > 0.0 && v.abs() < 0.05 {
        return fmt_num(Some(v));
    }
    let neg = v < 0.0;
    let abs_v = v.abs();
    let raw = format!("{abs_v:.1}");
    let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
    let mut parts = trimmed.split('.');
    let int_part = parts.next().unwrap_or("0");
    let frac_part = parts.next();
    let mut with_commas = String::new();
    for (i, ch) in int_part.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            with_commas.push(',');
        }
        with_commas.push(ch);
    }
    let int_fmt: String = with_commas.chars().rev().collect();
    let sign = if neg { "-" } else { "" };
    match frac_part {
        Some(f) if !f.is_empty() => format!("{sign}{int_fmt}.{f}"),
        _ => format!("{sign}{int_fmt}"),
    }
}

fn fmt_val_1(v: &Value) -> String {
    fmt_1dp(v.as_f64())
}

fn pct(v: Option<f64>) -> String {
    match v {
        None => "—".into(),
        Some(x) => {
            let p = x * 100.0;
            if p.abs() > 0.0 && p.abs() < 0.1 {
                format!("{}%", fmt_num(Some(p)))
            } else {
                format!("{}%", fmt_1dp(Some(p)))
            }
        }
    }
}

fn fmt_local_window(
    started_unix: Option<i64>,
    ended_unix: Option<i64>,
    actual_dur: Option<f64>,
    started_at: Option<&str>,
    ended_at: Option<&str>,
    lang: Lang,
) -> String {
    if let (Some(su), Some(eu)) = (started_unix, ended_unix) {
        if let (Some(s_utc), Some(e_utc)) = (
            DateTime::<Utc>::from_timestamp(su, 0),
            DateTime::<Utc>::from_timestamp(eu, 0),
        ) {
            let s_loc = s_utc.with_timezone(&Local);
            let e_loc = e_utc.with_timezone(&Local);
            let offset_s = s_loc.format("%:z").to_string();
            let dur_s = actual_dur
                .map(|d| d.round().max(1.0) as i64)
                .unwrap_or_else(|| (eu - su).max(0));
            let range_s = if s_loc.date_naive() == e_loc.date_naive() {
                format!(
                    "{} — {}",
                    s_loc.format("%Y-%m-%d %H:%M:%S"),
                    e_loc.format("%H:%M:%S")
                )
            } else {
                format!(
                    "{} — {}",
                    s_loc.format("%Y-%m-%d %H:%M:%S"),
                    e_loc.format("%Y-%m-%d %H:%M:%S")
                )
            };
            return format!("{range_s} (UTC{offset_s} · {dur_s}s)");
        }
    }
    if let Some(sa) = started_at {
        return format!("{sa} — {}", ended_at.unwrap_or("—"));
    }
    i18n::rpt("diag_no_win", lang).to_string()
}

fn utc_str(ts: i64) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

fn badge(text: &str, tone: &str) -> String {
    let cls = if tone.is_empty() {
        "badge".to_string()
    } else {
        format!("badge {tone}")
    };
    format!(r#"<span class="{cls}">{}</span>"#, escape_html(text))
}

fn chart_svg(values: &[Option<f64>]) -> String {
    let top = values.iter().filter_map(|v| *v).fold(0.0_f64, f64::max);
    let top = if top == 0.0 { 1.0 } else { top };
    let n = values.len();
    if n < 2 {
        return r##"<svg aria-hidden="true" viewBox="0 0 400 80" preserveAspectRatio="none"><path d="M0 5H400M0 40H400M0 75H400" stroke="#e1e9ed" stroke-dasharray="3 4"/><g stroke="currentColor" fill="currentColor" stroke-width="1.7" stroke-linecap="round"></g></svg>"##.into();
    }
    let width = n.div_ceil(360).max(1);
    let mut parts = Vec::new();
    let mut previous: Option<(f64, f64)> = None;
    let mut i = 0;
    while i < n {
        let end = (i + width).min(n);
        let group = &values[i..end];
        if group.iter().any(|v| v.is_none()) {
            previous = None;
            i += width;
            continue;
        }
        let mut min_idx = 0;
        let mut max_idx = 0;
        let mut min_v = group[0].unwrap();
        let mut max_v = group[0].unwrap();
        for (j, val) in group.iter().enumerate() {
            let v = val.unwrap();
            if v < min_v {
                min_v = v;
                min_idx = j;
            }
            if v > max_v {
                max_v = v;
                max_idx = j;
            }
        }
        let mut pts = BTreeSet::new();
        pts.insert(0);
        pts.insert(group.len() - 1);
        pts.insert(min_idx);
        pts.insert(max_idx);
        for j in pts {
            let x = (i + j) as f64 * 396.0 / (n - 1) as f64 + 2.0;
            let y = 75.0 - 70.0 * group[j].unwrap() / top;
            if let Some((px, py)) = previous {
                parts.push(format!(
                    r#"<line x1="{px:.1}" y1="{py:.1}" x2="{x:.1}" y2="{y:.1}"/>"#
                ));
            } else {
                parts.push(format!(r#"<circle cx="{x:.1}" cy="{y:.1}" r="1"/>"#));
            }
            previous = Some((x, y));
        }
        i += width;
    }
    format!(
        r##"<svg aria-hidden="true" viewBox="0 0 400 80" preserveAspectRatio="none"><path d="M0 5H400M0 40H400M0 75H400" stroke="#e1e9ed" stroke-dasharray="3 4"/><g stroke="currentColor" fill="currentColor" stroke-width="1.7" stroke-linecap="round">{}</g></svg>"##,
        parts.join("")
    )
}

fn build_l0_card(name: &str, item: Option<&Value>, lang: Lang) -> L0MetricCardView<'static> {
    let label = i18n::metric_label(name, lang);
    let unit = i18n::metric_unit(name, lang);
    let no_complete_msg = i18n::rpt("l0_no_complete", lang);
    let Some(it) = item.filter(|v| !v["peak"].is_null()) else {
        return L0MetricCardView {
            label,
            unit,
            has_data: false,
            no_complete_msg,
            peak: String::new(),
            peak_lbl: "",
            first_peak_lbl: "",
            peak_at: String::new(),
            chart_svg: String::new(),
            p95: String::new(),
            valid_pts_lbl: "",
            observed: 0,
            expected: 0,
        };
    };
    let at_raw = it.get("peak_at").and_then(|v| v.as_str()).unwrap_or("");
    let at = at_raw.replace('T', " ");
    let at_short: String = at.chars().take(19).collect();
    let vals: Vec<Option<f64>> = it["values"]
        .as_array()
        .map(|a| a.iter().map(|v| v.as_f64()).collect())
        .unwrap_or_default();
    L0MetricCardView {
        label,
        unit,
        has_data: true,
        no_complete_msg,
        peak: fmt_val(&it["peak"]),
        peak_lbl: i18n::rpt("l0_peak_lbl", lang),
        first_peak_lbl: i18n::rpt("l0_first_peak", lang),
        peak_at: at_short,
        chart_svg: chart_svg(&vals),
        p95: fmt_val(&it["p95"]),
        valid_pts_lbl: i18n::rpt("l0_valid_pts", lang),
        observed: it["observed"].as_i64().unwrap_or(0),
        expected: it["expected"].as_i64().unwrap_or(0),
    }
}

fn build_replica_row(replica: &Value, ranged: bool) -> L0ReplicaRowView {
    let mut raw: Vec<String> = vec![replica["id"].as_str().unwrap_or("—").to_string()];
    if !ranged {
        let ts = replica["timestamp"]
            .as_str()
            .unwrap_or("—")
            .replace("+00:00", "Z");
        raw.push(ts);
        raw.push(replica["window"].as_str().unwrap_or("—").to_string());
    }
    for name in ["cpu", "memory"] {
        let st = replica.get(name);
        let ratio = st
            .and_then(|s| s.get("peak_percent_of_limit"))
            .and_then(|v| v.as_f64());
        raw.push(fmt_num(
            st.and_then(|s| s.get("peak")).and_then(|v| v.as_f64()),
        ));
        raw.push(match ratio {
            Some(r) => format!("{}%", fmt_num(Some(r))),
            None => "—".into(),
        });
        if ranged {
            raw.push(match st {
                Some(s) if s.is_object() => format!(
                    "{}/{}",
                    s["observed"].as_i64().unwrap_or(0),
                    s["expected"].as_i64().unwrap_or(0)
                ),
                _ => "—".into(),
            });
        }
    }
    let text_cols = if ranged { 1 } else { 3 };
    let cells = raw
        .into_iter()
        .enumerate()
        .map(|(idx, text)| TableCell {
            text,
            numeric: idx >= text_cols,
        })
        .collect();
    L0ReplicaRowView { cells }
}

fn build_deployment_view(summary: &Value, lang: Lang) -> Option<L0DeploymentView<'static>> {
    let dep = summary.get("deployment").filter(|v| v.is_object())?;
    let rows: Vec<L0DepQuotaRow<'static>> = ["cpu", "memory"]
        .iter()
        .map(|metric| L0DepQuotaRow {
            metric_label: i18n::metric_label(metric, lang),
            metric_unit: i18n::metric_unit(metric, lang),
            request: fmt_val(&dep["requests"][metric]),
            limit: fmt_val(&dep["limits"][metric]),
        })
        .collect();
    let detail = if let Some(counts) = dep.get("restarts").and_then(|v| v.as_array()) {
        let n = if counts.iter().all(|v| v.is_i64()) {
            let sum: i64 = counts.iter().filter_map(|v| v.as_i64()).sum();
            fmt_num(Some(sum as f64))
        } else {
            "—".into()
        };
        let oom: Vec<String> = dep["last_oom"]
            .as_array()
            .map(|a| {
                a.iter()
                    .enumerate()
                    .filter(|(_, v)| v.as_bool().unwrap_or(false))
                    .map(|(i, _)| format!("P{:02}", i + 1))
                    .collect()
            })
            .unwrap_or_default();
        let oom_txt = if oom.is_empty() {
            i18n::none_found_label(lang).to_string()
        } else {
            oom.join(i18n::list_sep(lang))
        };
        i18n::rpt_l0_restarts_detail(&n, &oom_txt, lang)
    } else {
        i18n::rpt("l0_dep_hist_note", lang).to_string()
    };
    let summary_line = i18n::rpt_l0_dep_summary(
        dep["ready"].as_i64().unwrap_or(0),
        dep["desired"].as_i64().unwrap_or(0),
        dep["available"].as_i64().unwrap_or(0),
        lang,
    );
    Some(L0DeploymentView {
        heading: i18n::rpt("l0_dep_heading", lang),
        revision: dep["revision"].as_str().unwrap_or("").to_string(),
        summary_line,
        collected_at: dep["collected_at"].as_str().unwrap_or("").to_string(),
        template_col: i18n::rpt("l0_dep_template_col", lang),
        rows,
        detail,
    })
}

fn build_endpoint_shares_view(
    summary: &Value,
    lang: Lang,
) -> Option<L0EndpointSectionView<'static>> {
    let shares = summary
        .get("diagnostics")
        .and_then(|d| d.get("read_endpoint_shares"))
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())?;
    let rows = shares
        .iter()
        .map(|item| {
            let share = match item.get("share").and_then(|v| v.as_f64()) {
                Some(s) => format!("{}%", fmt_num(Some(s * 100.0))),
                None => "—".into(),
            };
            let suggested_weight = item
                .get("suggested_weight")
                .and_then(|v| v.as_i64())
                .map_or_else(|| "—".into(), |w| w.to_string());
            L0EndpointRowView {
                method: item["method"].as_str().unwrap_or("").to_string(),
                uri: item["uri"].as_str().unwrap_or("").to_string(),
                requests: fmt_val(&item["requests"]),
                share,
                suggested_weight,
            }
        })
        .collect();
    let columns = vec![
        TableCol {
            label: i18n::rpt("l0_ep_cols_method", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("l0_ep_cols_route", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("l0_ep_cols_reqs", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("l0_ep_cols_share", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("l0_ep_cols_weight", lang).into(),
            numeric: true,
        },
    ];
    Some(L0EndpointSectionView {
        heading: i18n::rpt("l0_ep_heading", lang),
        columns,
        rows,
        note: i18n::rpt("l0_ep_note", lang),
    })
}

pub fn render_l0(summary: &Value) -> String {
    render_l0_lang(summary, Lang::En)
}

pub fn render_l0_lang(summary: &Value, lang: Lang) -> String {
    let target = &summary["target"];
    let range = summary.get("range").filter(|v| v.is_object());
    let ranged = range.is_some();
    let limits = &summary["limits_per_replica"];
    let history = summary.get("replica_history").is_some_and(|v| !v.is_null());

    let (caption, service_cards, service_agg_note) = if let Some(r) = range {
        let cap = i18n::rpt_l0_range_caption(
            &utc_str(r["start"].as_i64().unwrap_or(0)),
            &utc_str(r["end"].as_i64().unwrap_or(0)),
            r["step_seconds"].as_i64().unwrap_or(0),
            lang,
        );
        let cards: Vec<L0MetricCardView<'static>> = ["cpu", "memory", "qps", "backlog"]
            .iter()
            .map(|k| build_l0_card(k, summary["service"].get(*k), lang))
            .collect();
        let coverage = if history {
            i18n::rpt("l0_cov_hist", lang)
        } else {
            i18n::rpt("l0_cov_range", lang)
        };
        (cap, cards, i18n::rpt_l0_agg_note(coverage, lang))
    } else {
        (
            i18n::rpt("l0_snap_caption", lang).to_string(),
            Vec::new(),
            String::new(),
        )
    };
    let history_note = if history {
        i18n::rpt("l0_hist_note", lang).to_string()
    } else {
        String::new()
    };

    let gaps: Vec<&str> = summary["gaps"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .map(|m| i18n::metric_label(m, lang))
                .collect()
        })
        .unwrap_or_default();
    let gaps_notice = if !gaps.is_empty() {
        i18n::rpt_l0_gaps_notice_text(&gaps.join(i18n::list_sep(lang)), lang)
    } else {
        String::new()
    };

    let mut headings: Vec<String> = if ranged {
        vec![i18n::rpt("l0_col_replica", lang).into()]
    } else {
        vec![
            i18n::rpt("l0_col_replica", lang).into(),
            i18n::rpt("l0_col_time", lang).into(),
            i18n::rpt("l0_col_window", lang).into(),
        ]
    };
    for key in ["cpu", "memory"] {
        headings.push(format!(
            "{}{} / {}",
            i18n::metric_label(key, lang),
            if ranged {
                i18n::rpt("l0_col_peak", lang)
            } else {
                ""
            },
            i18n::metric_unit(key, lang),
        ));
        headings.push(i18n::rpt("l0_col_pct_limit", lang).into());
        if ranged {
            headings.push(i18n::rpt("l0_col_valid", lang).into());
        }
    }
    let text_cols = if ranged { 1 } else { 3 };
    let columns: Vec<TableCol> = headings
        .into_iter()
        .enumerate()
        .map(|(idx, label)| TableCol {
            label,
            numeric: idx >= text_cols,
        })
        .collect();
    let replica_rows: Vec<L0ReplicaRowView> = summary["replicas"]
        .as_array()
        .map(|a| a.iter().map(|r| build_replica_row(r, ranged)).collect())
        .unwrap_or_default();
    let rep_count = summary["replicas"].as_array().map(|a| a.len()).unwrap_or(0);
    let order_label = if summary.get("deployment").is_some_and(|v| v.is_object()) {
        i18n::rpt("l0_order_pod", lang)
    } else {
        i18n::rpt("l0_order_cfg", lang)
    };
    let subline = i18n::rpt_l0_replicas_sub(
        target["environment"].as_str().unwrap_or(""),
        target["revision"].as_str().unwrap_or(""),
        rep_count,
        lang,
    );
    let limits_note = i18n::rpt_l0_limits_note(
        order_label,
        &fmt_val(&limits["cpu"]),
        &fmt_val(&limits["memory"]),
        lang,
    );
    let title_suffix = i18n::rpt("l0_title_suffix", lang);
    let service = target["service"].as_str().unwrap_or("").to_string();

    L0ReportTemplate {
        html_lang: lang.html_lang(),
        title: format!("{BRAND} · {title_suffix} · {service}"),
        brand: BRAND,
        source_label: i18n::source_label(summary["source"].as_str().unwrap_or(""), lang),
        service,
        title_suffix,
        subline,
        caption,
        deployment: build_deployment_view(summary, lang),
        gaps_notice,
        service_heading: i18n::rpt("l0_service_heading", lang),
        service_cards,
        service_agg_note,
        history_note,
        replicas_heading: i18n::rpt("l0_replicas_heading", lang),
        columns,
        replica_rows,
        limits_note,
        endpoints: build_endpoint_shares_view(summary, lang),
        footer_note: i18n::rpt("l0_footer_note", lang),
        run_id_label: i18n::rpt("run_id_lbl", lang),
        run_id: summary["run"].as_str().unwrap_or("").to_string(),
    }
    .render()
    .expect("L0 askama template rendering must not fail")
}

fn pick_primary_hypothesis(hyps: &[Value]) -> Option<&Value> {
    if hyps.is_empty() {
        return None;
    }
    hyps.iter()
        .find(|h| h["code"].as_str() != Some("GENERATOR_BOTTLENECK"))
        .or_else(|| hyps.first())
}

fn scaling_verdict(
    layers: &[Value],
    svc_cpu_ratio: Option<f64>,
    svc_mem_ratio: Option<f64>,
    throttle_peak: Option<f64>,
    lang: Lang,
) -> (&'static str, &'static str, String) {
    let by_layer: HashMap<&str, &str> = layers
        .iter()
        .filter_map(|l| Some((l["layer"].as_str()?, l["status"].as_str()?)))
        .collect();
    if by_layer.get("pod_resources") == Some(&"suspect") {
        return (
            i18n::rpt("scale_bad_title", lang),
            "bad",
            i18n::rpt_scale_desc(
                "bad",
                &pct(svc_cpu_ratio),
                &pct(svc_mem_ratio),
                &pct(throttle_peak),
                lang,
            ),
        );
    }
    if by_layer.get("pod_resources") == Some(&"cleared") {
        return (
            i18n::rpt("scale_ok_title", lang),
            "ok",
            i18n::rpt_scale_desc(
                "ok",
                &pct(svc_cpu_ratio),
                &pct(svc_mem_ratio),
                &pct(throttle_peak),
                lang,
            ),
        );
    }
    if svc_cpu_ratio.is_some() || svc_mem_ratio.is_some() {
        return (
            i18n::rpt("scale_part_title", lang),
            "ok",
            i18n::rpt_scale_desc(
                "part",
                &pct(svc_cpu_ratio),
                &pct(svc_mem_ratio),
                &pct(throttle_peak),
                lang,
            ),
        );
    }
    if by_layer.get("generator") == Some(&"suspect") {
        return (
            i18n::rpt("scale_gen_title", lang),
            "warn",
            i18n::rpt("scale_gen_desc", lang).into(),
        );
    }
    (
        i18n::rpt("scale_unk_title", lang),
        "warn",
        i18n::rpt("scale_unk_desc", lang).into(),
    )
}

fn render_latency_breakdown(facts: &Value, lang: Lang) -> String {
    let shares = &facts["timing_shares"];
    let ttfb_share = shares["ttfb_share"].as_f64();
    let conn_share = shares["connect_tls_share"].as_f64();
    let recv_share = shares["receiving_share"].as_f64();
    if ttfb_share.is_none() && conn_share.is_none() && recv_share.is_none() {
        return String::new();
    }
    let lat = &facts["latency_ms"];
    let c_val = conn_share.unwrap_or(0.0).max(0.0);
    let t_val = ttfb_share.unwrap_or(0.0).max(0.0);
    let r_val = recv_share.unwrap_or(0.0).max(0.0);
    let total = c_val + t_val + r_val;
    if total <= 0.0 {
        return String::new();
    }
    let c_w = c_val / total * 100.0;
    let t_w = t_val / total * 100.0;
    let r_w = r_val / total * 100.0;

    let mut segs = String::new();
    if c_w > 0.0 {
        let lbl = i18n::rpt_lat_seg_lbl("conn", c_w, lang);
        segs.push_str(&format!(
            r#"<div class="bar-seg conn" style="width:{c_w:.2}%">{lbl}</div>"#
        ));
    }
    if t_w > 0.0 {
        let lbl = i18n::rpt_lat_seg_lbl("ttfb", t_w, lang);
        segs.push_str(&format!(
            r#"<div class="bar-seg ttfb" style="width:{t_w:.2}%">{lbl}</div>"#
        ));
    }
    if r_w > 0.0 {
        let lbl = i18n::rpt_lat_seg_lbl("recv", r_w, lang);
        segs.push_str(&format!(
            r#"<div class="bar-seg recv" style="width:{r_w:.2}%">{lbl}</div>"#
        ));
    }

    let srv_avg = facts["service"]
        .get("diagnostics")
        .and_then(|d| d.get("server_http_avg_ms_peak"))
        .and_then(|v| v.as_f64());
    let ttfb_p50 = shares["ttfb_p50_ms"].as_f64();
    let ttfb_ms = shares["ttfb_p95_ms"].as_f64();
    let is_ingress_queued = shares["ingress_queued"].as_bool().unwrap_or(false);
    let server_note = match (srv_avg, ttfb_p50, ttfb_ms) {
        (Some(sa), Some(p50), Some(p95)) => i18n::rpt_server_cmp_note(
            is_ingress_queued,
            &fmt_1dp(Some(sa)),
            &fmt_1dp(Some(p50)),
            &fmt_1dp(Some(p95)),
            lang,
        ),
        (Some(sa), None, Some(p95)) => i18n::rpt_server_cmp_note(
            is_ingress_queued,
            &fmt_1dp(Some(sa)),
            "",
            &fmt_1dp(Some(p95)),
            lang,
        ),
        _ => String::new(),
    };
    let bar_hdr = i18n::rpt_lat_bar_hdr(
        &fmt_val_1(&lat["p95"]),
        &fmt_val_1(&lat["p50"]),
        &fmt_val_1(&lat["p99"]),
        &fmt_val_1(&lat["max"]),
        lang,
    );

    format!(
        r#"<h2>{}</h2><div class="bar-card">{bar_hdr}<div class="bar-track">{segs}</div><div class="bar-legend"><span><i class="dot conn"></i>{}: {} ms ({})</span><span><i class="dot ttfb"></i><strong>{}: {} ms ({})</strong></span><span><i class="dot recv"></i>{}: {} ms ({})</span></div><small style="display:block;margin-top:6px">{}</small>{server_note}</div>"#,
        i18n::rpt("lat_where_heading", lang),
        i18n::rpt("lat_conn_lbl", lang),
        fmt_val_1(&shares["connect_tls_p95_ms"]),
        pct(Some(c_w / 100.0)),
        i18n::rpt("lat_ttfb_lbl", lang),
        fmt_1dp(ttfb_ms),
        pct(Some(t_w / 100.0)),
        i18n::rpt("lat_recv_lbl", lang),
        fmt_val_1(&shares["receiving_p95_ms"]),
        pct(Some(r_w / 100.0)),
        i18n::rpt("lat_norm_note", lang),
    )
}

fn render_app_subchecks(
    facts: &Value,
    app_layer_suspect: bool,
    ingress_queued: bool,
    lang: Lang,
) -> String {
    let Some(svc_diag) = facts["service"]
        .get("diagnostics")
        .filter(|v| v.is_object())
    else {
        return String::new();
    };
    if !svc_diag["available"].as_bool().unwrap_or(false) {
        return String::new();
    }
    let has_runtime_profiles = svc_diag
        .get("runtime_profiles")
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty());
    let missing: Vec<&str> = svc_diag["capability_coverage"]
        .as_object()
        .map(|cap_cov| {
            cap_cov
                .iter()
                .filter(|(k, ok)| {
                    !ok.as_bool().unwrap_or(false)
                        && !(has_runtime_profiles && k.as_str() == "jvm_runtime")
                })
                .map(|(k, _)| i18n::cap_label(k, lang))
                .collect()
        })
        .unwrap_or_default();
    let mut items = i18n::rpt_subchecks(
        svc_diag["jvm_gc_pause_peak"].as_f64(),
        svc_diag["jvm_threads_blocked_peak"].as_f64(),
        svc_diag["jvm_threads_waiting_peak"].as_f64(),
        svc_diag["hikaricp_active_ratio_peak"].as_f64(),
        svc_diag["hikaricp_pending_peak"].as_f64(),
        svc_diag["server_http_avg_ms_peak"].as_f64(),
        app_layer_suspect,
        ingress_queued,
        &missing,
        pct,
        fmt_num,
        escape_html,
        lang,
    );
    for (field, kind, default_name) in [
        ("runtime_profiles", "runtime", "service"),
        ("gateway_engines", "gateway", "ingress"),
    ] {
        if let Some(profs) = svc_diag.get(field).and_then(|v| v.as_array()) {
            for prof in profs {
                let eng_esc =
                    escape_html(prof.get("engine").and_then(|v| v.as_str()).unwrap_or(kind));
                let degraded = prof["degraded"].as_bool().unwrap_or(false);
                let summary_parts: Vec<String> = prof["signals"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter(|s| !degraded || s["breached"].as_bool() == Some(true))
                            .take(4)
                            .map(|s| {
                                let lbl = s["label"]
                                    .as_str()
                                    .or_else(|| s["name"].as_str())
                                    .unwrap_or("signal");
                                format!("{lbl} {}", crate::signal_profiles::format_signal_value(s))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let summary_esc = escape_html(&if summary_parts.is_empty() {
                    i18n::na_label(lang).to_string()
                } else {
                    summary_parts.join(" · ")
                });
                items.push(i18n::rpt_signal_profile_li(
                    kind,
                    default_name,
                    &eng_esc,
                    &summary_esc,
                    degraded,
                    lang,
                ));
            }
        }
    }
    if let Some(prof) = facts.get("profile").filter(|v| v.is_object()) {
        if let Some(top_fns) = prof["top_functions"].as_array().filter(|a| !a.is_empty()) {
            let src_esc = escape_html(prof["source"].as_str().unwrap_or("profile"));
            let dominant = prof.get("dominant_hotspot").is_some_and(|v| v.is_object());
            let top_parts: Vec<String> = top_fns
                .iter()
                .take(3)
                .filter_map(|f| {
                    let name = f["function"].as_str()?;
                    let s = f["self_pct"].as_f64().unwrap_or(0.0) * 100.0;
                    Some(format!("{name} ({s:.1}%)"))
                })
                .collect();
            let top_esc = escape_html(&top_parts.join(" · "));
            items.push(i18n::rpt_cpu_profile_li(&src_esc, &top_esc, dominant, lang));
        }
    }
    if let Some(dep_items) = facts
        .pointer("/dependencies/items")
        .and_then(|v| v.as_array())
    {
        for dep in dep_items {
            let cpu_r = dep
                .pointer("/metrics/cpu/peak_ratio_of_limit")
                .and_then(|v| v.as_f64());
            let mem_r = dep
                .pointer("/metrics/memory/peak_ratio_of_limit")
                .and_then(|v| v.as_f64());
            let thr = dep
                .pointer("/metrics/cpu_throttling/peak")
                .and_then(|v| v.as_f64());
            if cpu_r.is_none() && mem_r.is_none() && thr.is_none() {
                continue;
            }
            let degraded = thr.is_some_and(|t| t >= 0.15)
                || cpu_r.is_some_and(|c| c >= 0.80)
                || mem_r.is_some_and(|m| m >= 0.85)
                || dep
                    .pointer("/metrics/restarts_delta")
                    .and_then(|v| v.as_f64())
                    .is_some_and(|r| r > 0.0);
            let name_esc = escape_html(dep["name"].as_str().unwrap_or("dependency"));
            let cpu_pct = pct(cpu_r);
            let thr_pct = pct(thr);
            let mem_pct = pct(mem_r);
            items.push(i18n::rpt_dep_subcheck_li(
                &i18n::DepSubcheck {
                    name_esc: &name_esc,
                    kind: dep["kind"].as_str().unwrap_or("dep"),
                    is_mock: dep["mode"].as_str() == Some("mock"),
                    cpu_pct: &cpu_pct,
                    thr_pct: &thr_pct,
                    mem_pct: &mem_pct,
                    degraded,
                },
                lang,
            ));
            if let Some(dbe) = dep
                .pointer("/metrics/db_engine")
                .and_then(|v| v.as_object())
            {
                let eng_esc =
                    escape_html(dbe.get("engine").and_then(|v| v.as_str()).unwrap_or("db"));
                let host_io = dep
                    .pointer("/metrics/host_iowait/peak")
                    .and_then(|v| v.as_f64());
                let full_scan = dbe
                    .get("full_scan_rows_per_sec_peak")
                    .and_then(|v| v.as_f64());
                let tmp_spill = dbe
                    .get("disk_tmp_spills_per_sec_peak")
                    .and_then(|v| v.as_f64());
                let lock_ms = dbe
                    .get("lock_wait_ms_per_sec_peak")
                    .and_then(|v| v.as_f64());
                let fsyncs = dbe.get("disk_fsyncs_per_sec_peak").and_then(|v| v.as_f64());
                let conn_r = dbe
                    .get("connections_active_ratio_peak")
                    .and_then(|v| v.as_f64());
                let db_bad = tmp_spill.is_some_and(|v| v >= 10.0)
                    || full_scan.is_some_and(|v| v >= 50_000.0)
                    || lock_ms.is_some_and(|v| v >= 250.0)
                    || conn_r.is_some_and(|v| v >= 0.85)
                    || host_io.is_some_and(|v| v >= 0.15)
                    || fsyncs.is_some_and(|v| v >= 200.0);
                items.push(i18n::rpt_dep_db_engine_li(
                    &i18n::DepDbEngineSubcheck {
                        name_esc: &name_esc,
                        engine_esc: &eng_esc,
                        full_scan,
                        tmp_spill,
                        lock_ms,
                        fsyncs,
                        conn_pct: &pct(conn_r),
                        iowait_pct: &pct(host_io),
                        degraded: db_bad,
                    },
                    lang,
                ));
            }
            if let Some(ce) = dep
                .pointer("/metrics/cache_engine")
                .and_then(|v| v.as_object())
            {
                let eng_esc =
                    escape_html(ce.get("engine").and_then(|v| v.as_str()).unwrap_or("cache"));
                let hit_ratio_min = ce.get("hit_ratio_min").and_then(|v| v.as_f64());
                let evicted_per_sec = ce.get("evicted_keys_per_sec_peak").and_then(|v| v.as_f64());
                let mem_r = ce.get("memory_used_ratio_peak").and_then(|v| v.as_f64());
                let frag_ratio = ce
                    .get("mem_fragmentation_ratio_peak")
                    .and_then(|v| v.as_f64());
                let blocked_clients = ce.get("blocked_clients_peak").and_then(|v| v.as_f64());
                let cache_bad = !crate::middleware::cache_engine_symptoms(ce).is_empty();
                items.push(i18n::rpt_dep_cache_engine_li(
                    &i18n::DepCacheEngineSubcheck {
                        name_esc: &name_esc,
                        engine_esc: &eng_esc,
                        hit_ratio_min,
                        evicted_per_sec,
                        mem_pct: &pct(mem_r),
                        frag_ratio,
                        blocked_clients,
                        degraded: cache_bad,
                    },
                    lang,
                ));
            }
            if let Some(mq) = dep
                .pointer("/metrics/mq_engine")
                .and_then(|v| v.as_object())
            {
                let eng_esc =
                    escape_html(mq.get("engine").and_then(|v| v.as_str()).unwrap_or("mq"));
                let lag_peak = mq.get("consumer_lag_peak").and_then(|v| v.as_f64());
                let lag_delta = mq.get("consumer_lag_delta").and_then(|v| v.as_f64());
                let skew_ratio = mq.get("partition_skew_ratio_peak").and_then(|v| v.as_f64());
                let unacked_peak = mq.get("unacked_messages_peak").and_then(|v| v.as_f64());
                let broker_issues_peak = mq.get("broker_issues_peak").and_then(|v| v.as_f64());
                let mq_bad = !crate::middleware::mq_engine_symptoms(mq).is_empty();
                items.push(i18n::rpt_dep_mq_engine_li(
                    &i18n::DepMqEngineSubcheck {
                        name_esc: &name_esc,
                        engine_esc: &eng_esc,
                        lag_peak,
                        lag_delta,
                        skew_ratio,
                        unacked_peak,
                        broker_issues_peak,
                        degraded: mq_bad,
                    },
                    lang,
                ));
            }
            for (ptr, kind) in [
                ("/metrics/middleware_engines", "middleware"),
                ("/metrics/gateway_engines", "gateway"),
            ] {
                if let Some(profs) = dep.pointer(ptr).and_then(|v| v.as_array()) {
                    for prof in profs {
                        let eng_esc = escape_html(
                            prof.get("engine").and_then(|v| v.as_str()).unwrap_or(kind),
                        );
                        let degraded = prof["degraded"].as_bool().unwrap_or(false);
                        let summary_parts: Vec<String> = prof["signals"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter(|s| !degraded || s["breached"].as_bool() == Some(true))
                                    .take(4)
                                    .map(|s| {
                                        let lbl = s["label"]
                                            .as_str()
                                            .or_else(|| s["name"].as_str())
                                            .unwrap_or("signal");
                                        format!(
                                            "{lbl} {}",
                                            crate::signal_profiles::format_signal_value(s)
                                        )
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let summary_esc = escape_html(&if summary_parts.is_empty() {
                            i18n::na_label(lang).to_string()
                        } else {
                            summary_parts.join(" · ")
                        });
                        items.push(i18n::rpt_signal_profile_li(
                            kind,
                            &name_esc,
                            &eng_esc,
                            &summary_esc,
                            degraded,
                            lang,
                        ));
                    }
                }
            }
        }
    }
    if items.is_empty() {
        String::new()
    } else {
        format!(r#"<ul class="subchecks">{}</ul>"#, items.join(""))
    }
}

fn render_l3_chain_panel(facts: &Value, lang: Lang) -> String {
    let Some(ca) = facts.get("chain_analysis").filter(|v| v.is_object()) else {
        return String::new();
    };
    let empty_vec = Vec::new();
    let hops = ca["hops"].as_array().unwrap_or(&empty_vec);
    let resil = &ca["resilience"];
    let e2e = &ca["e2e_latency_ms"];
    let late_probe = &ca["late_callback_probe"];
    let bn = ca.get("bottleneck_hop").filter(|v| v.is_object());

    let weighted_hops: Vec<&Value> = hops
        .iter()
        .filter(|h| h["share_of_e2e"].as_f64().is_some_and(|s| s > 0.0))
        .collect();
    let bar_html = if !weighted_hops.is_empty() {
        let mut segs = String::new();
        let mut legend = String::new();
        for (idx, h) in weighted_hops.iter().enumerate() {
            let color = HOP_PALETTE[idx % HOP_PALETTE.len()];
            let w = h["share_of_e2e"].as_f64().unwrap() * 100.0;
            let svc = h["service"].as_str().unwrap_or("");
            let kind = h["kind"].as_str().unwrap_or("");
            let lbl = if w >= 16.0 {
                format!("{} {w:.0}%", escape_html(svc))
            } else {
                String::new()
            };
            segs.push_str(&format!(
                r#"<div class="bar-seg" style="width:{w:.2}%;background:{color}">{lbl}</div>"#
            ));
            legend.push_str(&format!(
                r#"<span><i class="dot" style="background:{color}"></i><strong>{}</strong> ({}): {} ms ({w:.1}%)</span>"#,
                escape_html(svc),
                escape_html(kind),
                fmt_val(&h["p95_ms"]),
            ));
        }
        let bar_hdr = i18n::rpt_l3_bar_hdr(
            &fmt_val(&e2e["p95"]),
            ca["total_traces"].as_i64().unwrap_or(0),
            ca["completed_traces"].as_i64().unwrap_or(0),
            ca["failed_traces"].as_i64().unwrap_or(0),
            lang,
        );
        format!(
            r#"<div class="bar-card">{bar_hdr}<div class="bar-track">{segs}</div><div class="bar-legend">{legend}</div></div>"#
        )
    } else {
        String::new()
    };

    let mut hop_rows = String::new();
    for h in hops {
        let mode = h["mode"].as_str().unwrap_or("");
        let (m_txt, m_tone) = i18n::chain_mode_meta(mode, lang);
        let is_bn = bn.is_some_and(|b| b["service"] == h["service"] && b["kind"] == h["kind"]);
        let bn_tag = if is_bn {
            format!(" {}", badge(i18n::rpt("l3_bn_badge", lang), "bad"))
        } else {
            String::new()
        };
        hop_rows.push_str(&format!(
            r#"<tr><td><strong>{}</strong>{bn_tag}</td><td>{}</td><td>{}</td><td class="num">{}</td><td class="num">{}</td><td class="num"><strong>{}</strong></td><td class="num">{}</td><td class="num">{}</td></tr>"#,
            escape_html(h["service"].as_str().unwrap_or("")),
            escape_html(h["kind"].as_str().unwrap_or("")),
            badge(m_txt, m_tone),
            h["observed_hops"].as_i64().unwrap_or(0),
            fmt_val(&h["p50_ms"]),
            fmt_val(&h["p95_ms"]),
            pct(h["share_of_e2e"].as_f64()),
            h["error_count"].as_i64().unwrap_or(0),
        ));
    }
    if hop_rows.is_empty() {
        hop_rows.push_str(i18n::rpt("l3_empty_hops", lang));
    }
    let table_html = format!(
        r#"<div class="pane"><table class="wrap"><thead>{}</thead><tbody>{hop_rows}</tbody></table></div>"#,
        i18n::rpt("l3_hop_cols", lang),
    );

    let late_txt = i18n::rpt_l3_late_probe_txt(
        late_probe.get("passed").and_then(|v| v.as_bool()),
        late_probe
            .get("attempted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        &late_probe["status"].to_string(),
        lang,
    );
    let resil_bar = i18n::rpt_l3_resil_bar(
        &escape_html(&late_txt),
        resil["total_retries"].as_i64().unwrap_or(0),
        resil["duplicate_deliveries"].as_i64().unwrap_or(0),
        resil["consumer_restarts"].as_i64().unwrap_or(0),
        resil["late_callbacks_rejected"].as_i64().unwrap_or(0),
        resil["marker_missing_rejected"].as_i64().unwrap_or(0),
        lang,
    );

    let mut disclosure_lines = Vec::new();
    let mock_svcs: Vec<&str> = ca["services"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|s| s["mode"].as_str() == Some("mock"))
                .filter_map(|s| s["name"].as_str())
                .collect()
        })
        .unwrap_or_default();
    if !mock_svcs.is_empty() {
        disclosure_lines.push(i18n::rpt_l3_mock_disclosure(&mock_svcs.join(", "), lang));
    }
    if let Some(diffs) = ca["environment_diffs"].as_array() {
        for d in diffs {
            if let Some(s) = d.as_str() {
                disclosure_lines.push(s.to_string());
            }
        }
    }
    let disclosure_html = if !disclosure_lines.is_empty() {
        let lis: String = disclosure_lines
            .iter()
            .map(|l| format!("<li>{}</li>", escape_html(l)))
            .collect();
        format!(
            r#"<aside><strong>{}</strong><ul class="clean">{lis}</ul></aside>"#,
            i18n::rpt("l3_disclosure_title", lang)
        )
    } else {
        String::new()
    };

    format!(
        "<h2>{}</h2>{bar_html}{table_html}{resil_bar}{disclosure_html}",
        i18n::rpt("l3_heading", lang)
    )
}

/// Returns `(strip_html, context_mock_notice_html, iso_details_html)` so mock boundaries
/// surface up front in Section 1, the 4-pill status strip sits in Section 2, and the full
/// 6-domain isolation table tucks cleanly into Section 4 Reference Details.
fn render_l2_lifecycle_parts(facts: &Value, lang: Lang) -> (String, String, String) {
    let Some(wl) = facts.get("write_lifecycle").filter(|v| v.is_object()) else {
        return (String::new(), String::new(), String::new());
    };
    let probe = &wl["misrouting_probe"];
    let drain = &wl["drain"];
    let cln = &wl["cleanup"];
    let res = &wl["residue_check"];
    let sub_lat = &wl["submit_latency_ms"];
    let comp_lat = &wl["completion_latency_ms"];

    let stage_pill = |title: &str, passed: Option<bool>, detail: &str| -> String {
        let (st_txt, st_tone, cls) = match passed {
            Some(true) => (i18n::rpt("l2_pass", lang), "ok", ""),
            Some(false) => (i18n::rpt("l2_fail", lang), "bad", " fail"),
            None => (i18n::rpt("l2_skip", lang), "warn", " skip"),
        };
        format!(
            r#"<div class="l2-pill{cls}"><div class="l2-pill-head"><span>{}</span>{}</div><div class="l2-pill-desc">{}</div></div>"#,
            escape_html(title),
            badge(st_txt, st_tone),
            escape_html(detail),
        )
    };

    let probe_passed = probe.get("passed").and_then(|v| v.as_bool());
    let probe_detail = i18n::rpt_l2_stage_detail(
        1,
        probe_passed,
        &probe["status"].to_string(),
        &probe["expected_statuses"].to_string(),
        "",
        "",
        lang,
    );
    let term_ok_all = wl["terminal_success_rate"].as_f64() == Some(1.0)
        && wl["submit_success_rate"].as_f64() == Some(1.0)
        && wl["terminal_ok"].as_i64().unwrap_or(0) > 0;
    let term_detail = i18n::rpt_l2_stage_detail(
        2,
        Some(term_ok_all),
        &pct(wl["submit_success_rate"].as_f64()),
        &fmt_val(&sub_lat["p95"]),
        &pct(wl["terminal_success_rate"].as_f64()),
        &fmt_val(&comp_lat["p95"]),
        lang,
    );
    let drained = drain.get("drained_cleanly").and_then(|v| v.as_bool());
    let drain_to = drain
        .get("drain_timeout_seconds")
        .and_then(|v| v.as_i64())
        .map_or_else(|| "—".into(), |v| v.to_string());
    let drain_detail = i18n::rpt_l2_stage_detail(3, drained, &drain_to, "", "", "", lang);
    let cln_res_ok =
        cln["passed"].as_bool().unwrap_or(false) && res["passed"].as_bool().unwrap_or(false);
    let cln_res_detail = i18n::rpt_l2_stage_detail(
        4,
        Some(cln_res_ok),
        &cln["status"].to_string(),
        &fmt_val(&cln["duration_seconds"]),
        &res["remaining"].to_string(),
        "",
        lang,
    );

    let mut dep_rows = String::new();
    let mut mock_names = Vec::new();
    let mut dep_count: usize = 0;
    if let Some(iso) = wl.get("isolation_dependencies").and_then(|v| v.as_object()) {
        let sorted: BTreeMap<&String, &Value> = iso.iter().collect();
        dep_count = sorted.len();
        for (domain, mode_val) in sorted {
            let mode = mode_val.as_str().unwrap_or("");
            let (m_txt, m_tone) = i18n::iso_mode_meta(mode, lang);
            let d_label = i18n::iso_domain_label(domain, lang);
            if mode == "mock" {
                mock_names.push(d_label);
            }
            dep_rows.push_str(&format!(
                "<tr><td>{}</td><td>{}</td></tr>",
                escape_html(d_label),
                badge(m_txt, m_tone),
            ));
        }
    }
    let mock_warn = if !mock_names.is_empty() {
        i18n::rpt_l2_mock_warn(&escape_html(&mock_names.join(i18n::list_sep(lang))), lang)
    } else {
        String::new()
    };
    let dep_details = if !dep_rows.is_empty() {
        format!(
            r#"<details class="sub-details"><summary><span>{}</span><small>{}</small></summary><div class="pane" style="margin-top:8px"><table><thead>{}</thead><tbody>{dep_rows}</tbody></table></div></details>"#,
            escape_html(&i18n::rpt_l2_iso_details_summary(dep_count, lang)),
            i18n::rpt("app_toggle", lang),
            i18n::rpt("l2_iso_cols", lang),
        )
    } else {
        String::new()
    };

    let pills = format!(
        "{}{}{}{}",
        stage_pill(i18n::rpt("l2_s1", lang), probe_passed, &probe_detail),
        stage_pill(i18n::rpt("l2_s2", lang), Some(term_ok_all), &term_detail),
        stage_pill(i18n::rpt("l2_s3", lang), drained, &drain_detail),
        stage_pill(i18n::rpt("l2_s4", lang), Some(cln_res_ok), &cln_res_detail),
    );
    let fairness_warn = wl
        .get("async_fairness")
        .filter(|v| v.get("starvation_suspected").and_then(|b| b.as_bool()) == Some(true))
        .and_then(|v| v["summary"].as_str())
        .filter(|s| !s.is_empty())
        .map(|s| i18n::rpt_l2_fairness_warn(&escape_html(s), lang))
        .unwrap_or_default();
    let strip = format!(
        r#"<h2>{}</h2><div class="l2-strip">{pills}</div>{fairness_warn}"#,
        i18n::rpt("l2_heading", lang)
    );
    (strip, mock_warn, dep_details)
}

fn build_runtime_params(facts: &Value) -> Vec<ParamChip> {
    let Some(obj) = facts.get("runtime_params").and_then(|v| v.as_object()) else {
        return Vec::new();
    };
    obj.iter()
        .map(|(k, v)| ParamChip {
            key: k.clone(),
            value: v.as_str().unwrap_or("").to_string(),
        })
        .collect()
}

fn build_tuning_cards(diagnosis: &Value, lang: Lang) -> Vec<TuningCardView<'static>> {
    let Some(items) = diagnosis
        .get("tuning_recommendations")
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    let mut cards = Vec::with_capacity(items.len());
    for item in items {
        let cat = item["category"].as_str().unwrap_or("");
        let dir = item["direction"].as_str().unwrap_or("optimize");
        let (dir_label, dir_tone) = i18n::tuning_direction_meta(dir, lang);
        let is_hold = dir == "hold";
        let title = i18n::tuning_category_label(cat, lang);
        // Re-render concurrency_sizing dynamically when structured worker_concurrency data is present
        // so improved concise copy applies even when rendering older diagnosis.json files.
        let summary_raw = if cat == "concurrency_sizing" {
            if let Some(ws) = diagnosis
                .pointer("/facts/write_lifecycle/worker_concurrency")
                .filter(|v| v.is_object())
            {
                i18n::rpt_l2_worker_detail(
                    ws["status"].as_str().unwrap_or("underprovisioned"),
                    ws["observed_inflight_per_replica"].as_f64().unwrap_or(0.0),
                    ws["queue_amplification_ratio"].as_f64(),
                    ws["replicas"].as_i64().unwrap_or(1),
                    ws["recommended_per_replica"].as_i64(),
                    ws["recommended_min_per_replica"].as_i64(),
                    ws["recommended_max_per_replica"].as_i64(),
                    ws["recommended_total"].as_i64(),
                    ws["limiting_resource"].as_str().unwrap_or("unobserved"),
                    ws["headroom_summary"].as_str().unwrap_or("—"),
                    lang,
                )
            } else {
                item["summary"].as_str().unwrap_or("").to_string()
            }
        } else {
            item["summary"].as_str().unwrap_or("").to_string()
        };
        let summary_html = render_inline_code_html(&summary_raw);
        let knobs = item["typical_knobs"].as_str().unwrap_or("").to_string();
        let guardrails_html = render_inline_code_html(item["guardrails"].as_str().unwrap_or(""));
        let target_txt = if let Some(sv) = item.get("suggested_value").filter(|v| v.is_object()) {
            if let Some(per_r) = sv.get("per_replica").and_then(|v| v.as_i64()) {
                let range_txt = sv
                    .get("range_per_replica")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 2)
                    .and_then(|a| {
                        let lo = a[0].as_i64().unwrap_or(per_r);
                        let hi = a[1].as_i64().unwrap_or(per_r);
                        if lo == hi {
                            None
                        } else {
                            Some(format!("{lo}–{hi}"))
                        }
                    })
                    .unwrap_or_default();
                let total = sv.get("total").and_then(|v| v.as_i64()).unwrap_or(per_r);
                let reps = sv.get("replicas").and_then(|v| v.as_i64()).unwrap_or(1);
                i18n::rpt_tuning_target_val(per_r, &range_txt, total, reps, lang)
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        cards.push(TuningCardView {
            is_hold,
            title,
            dir_tone,
            dir_label,
            summary_html,
            target_txt,
            knobs,
            guardrails_html,
        });
    }
    cards
}

fn render_error_breakdown_panel(facts: &Value, lang: Lang) -> String {
    let Some(err_bd) = facts.get("error_breakdown").and_then(|v| v.as_array()) else {
        return String::new();
    };
    if err_bd.is_empty() {
        return String::new();
    }
    let mut rows = String::new();
    for item in err_bd.iter().take(10) {
        let code = escape_html(item["code"].as_str().unwrap_or("error"));
        let count = item["count"].as_u64().unwrap_or(0);
        let sample = escape_html(item["sample"].as_str().unwrap_or("—"));
        rows.push_str(&format!(
            "<tr><td><code>{code}</code></td><td class=\"num\"><strong>{count}</strong></td><td>{sample}</td></tr>"
        ));
    }
    format!(
        r#"{}<div class="pane"><table class="wrap"><thead>{}</thead><tbody>{rows}</tbody></table></div>"#,
        i18n::rpt("err_breakdown_heading", lang),
        i18n::rpt("err_breakdown_cols", lang),
    )
}

fn render_by_step_panel(facts: &Value, max_p95_limit: Option<f64>, lang: Lang) -> String {
    let Some(by_step) = facts.get("by_step").and_then(|v| v.as_array()) else {
        return String::new();
    };
    if by_step.len() < 2 {
        return String::new();
    }
    let p95_vals: Vec<f64> = by_step
        .iter()
        .filter_map(|st| st["latency_ms"]["p95"].as_f64())
        .collect();
    let slowest = p95_vals
        .iter()
        .copied()
        .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.max(x))));
    let fastest = p95_vals
        .iter()
        .copied()
        .fold(None::<f64>, |acc, x| Some(acc.map_or(x, |m| m.min(x))));

    let mut rows = String::new();
    for st in by_step {
        let p95 = st["latency_ms"]["p95"].as_f64();
        let breached = matches!((max_p95_limit, p95), (Some(lim), Some(p)) if p > lim);
        let is_slowest = matches!((slowest, fastest, p95), (Some(sl), Some(fa), Some(p)) if p95_vals.len() >= 2 && (p - sl).abs() < 1e-9 && sl > fa * 1.5);
        let biz_rate = st["business_request_success_rate"].as_f64();
        let biz_bad = biz_rate.is_some_and(|r| r < 1.0);
        let mut tag = String::new();
        if breached {
            tag.push(' ');
            tag.push_str(&badge(i18n::rpt("step_breach", lang), "bad"));
        } else if is_slowest {
            tag.push(' ');
            tag.push_str(&badge(i18n::rpt("step_slowest", lang), "warn"));
        }
        if biz_bad {
            tag.push(' ');
            tag.push_str(&badge(i18n::rpt("step_biz_bad", lang), "bad"));
        }
        rows.push_str(&format!(
            r#"<tr><td><strong>{}</strong>{tag}</td><td class="num">{} ({})</td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td><td class="num"><strong>{}</strong></td><td class="num">{}</td></tr>"#,
            escape_html(st["name"].as_str().unwrap_or("")),
            st["requests"].as_i64().unwrap_or(0),
            pct(st["request_share"].as_f64()),
            pct(biz_rate),
            st["http_failed"].as_i64().unwrap_or(0),
            fmt_val_1(&st["latency_ms"]["p50"]),
            fmt_1dp(p95),
            fmt_val_1(&st["ttfb_ms"]["p95"]),
        ));
    }
    let sel_note = if facts["planned"].get("selection").and_then(|v| v.as_str()) == Some("weighted")
    {
        i18n::rpt("step_sel_weighted", lang)
    } else {
        i18n::rpt("step_sel_seq", lang)
    };
    format!(
        r#"{}<div class="pane"><table class="wrap"><thead>{}</thead><tbody>{rows}</tbody></table></div>"#,
        i18n::rpt_bystep_heading(sel_note, by_step.len(), lang),
        i18n::rpt("step_cols", lang),
    )
}

/// Returns `(main_span_html, ref_samples_html)` so rich span breakdowns appear in Section 2
/// while uncollected raw W3C trace_id samples sit cleanly in Section 4 Reference Details.
fn render_trace_breakdown_parts(facts: &Value, lang: Lang) -> (String, String) {
    let Some(tb) = facts.get("trace_breakdown").filter(|v| v.is_object()) else {
        return (String::new(), String::new());
    };
    let empty_vec = Vec::new();
    let top_spans = tb["top_spans"].as_array().unwrap_or(&empty_vec);
    let traces = tb["traces"].as_array().unwrap_or(&empty_vec);
    let slow_traces = tb["slow_traces"].as_array().unwrap_or(&empty_vec);
    if top_spans.is_empty() && slow_traces.is_empty() && traces.is_empty() {
        return (String::new(), String::new());
    }

    let backend = tb["backend"].as_str().unwrap_or("");
    let backend_status = tb["backend_status"].as_str().unwrap_or("");
    let backend_error = tb["backend_error"].as_str();
    let found = tb["found_traces"].as_u64().unwrap_or(0);
    let queried = tb["queried_traces"].as_u64().unwrap_or(0);
    let total_spans = tb["total_spans"].as_u64().unwrap_or(0);

    let mut html = String::new();
    if !top_spans.is_empty() {
        let weighted: Vec<&Value> = top_spans
            .iter()
            .take(5)
            .filter(|s| s["share_of_trace_avg"].as_f64().is_some_and(|v| v > 0.0))
            .collect();
        let sum_share: f64 = weighted
            .iter()
            .filter_map(|s| s["share_of_trace_avg"].as_f64())
            .sum();
        let norm = if sum_share > 1.0 { sum_share } else { 1.0 };

        let bar_html = if !weighted.is_empty() {
            let mut segs = String::new();
            let mut legend = String::new();
            for (idx, sp) in weighted.iter().enumerate() {
                let color = HOP_PALETTE[idx % HOP_PALETTE.len()];
                let raw_sh = sp["share_of_trace_avg"].as_f64().unwrap_or(0.0);
                let w = (raw_sh / norm) * 100.0;
                let op = sp["operation"].as_str().unwrap_or("");
                let short_op = compact_bar_label(op, 44);
                let lbl = if w >= 18.0 {
                    format!("{} {:.0}%", escape_html(&short_op), raw_sh * 100.0)
                } else {
                    String::new()
                };
                segs.push_str(&format!(
                    r#"<div class="bar-seg" style="width:{w:.2}%;background:{color}" title="{}">{lbl}</div>"#,
                    escape_html(op),
                ));
                legend.push_str(&format!(
                    r#"<span><i class="dot" style="background:{color}"></i><code title="{}">{}</code> ({}): {} ms ({:.1}%)</span>"#,
                    escape_html(op),
                    escape_html(&compact_operation_label(op)),
                    escape_html(i18n::trace_kind_label(
                        sp["kind"].as_str().unwrap_or("internal"),
                        lang
                    )),
                    fmt_val_1(&sp["total_ms_per_trace_avg"]),
                    raw_sh * 100.0,
                ));
            }
            format!(
                r#"<div class="bar-card">{}<div class="bar-track">{segs}</div><div class="bar-legend">{legend}</div></div>"#,
                i18n::rpt_trace_bar_hdr(&escape_html(backend), found, queried, total_spans, lang)
            )
        } else {
            String::new()
        };

        let render_span_row = |sp: &Value| -> String {
            let kind = sp["kind"].as_str().unwrap_or("internal");
            let kind_tone = match kind {
                "db" => "warn",
                "http_client" => "bad",
                "messaging" => "warn",
                _ => "",
            };
            let n1_tag = if sp["n_plus_one_suspect"].as_bool() == Some(true) {
                format!(" {}", badge(i18n::rpt("trace_n1_badge", lang), "bad"))
            } else {
                String::new()
            };
            let peer_tag = match sp.get("peer").and_then(|v| v.as_str()) {
                Some(p) if !p.is_empty() => {
                    format!(r#"<small class="peer">{}</small>"#, escape_html(p))
                }
                _ => String::new(),
            };
            let share_txt = pct(sp["share_of_trace_avg"].as_f64());
            format!(
                r#"<tr><td><code>{}</code>{n1_tag}{peer_tag}</td><td>{}</td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td><td class="num"><strong>{} ms</strong></td><td class="num"><strong>{}</strong></td></tr>"#,
                escape_html(sp["operation"].as_str().unwrap_or("")),
                badge(i18n::trace_kind_label(kind, lang), kind_tone),
                fmt_val_1(&sp["avg_calls_per_trace"]),
                fmt_val_1(&sp["p50_ms"]),
                fmt_val_1(&sp["p95_ms"]),
                fmt_val_1(&sp["total_ms_per_trace_avg"]),
                escape_html(&share_txt),
            )
        };

        let mut step_groups: Vec<(&str, &Vec<Value>)> = tb
            .get("by_step")
            .and_then(|v| v.as_object())
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        let arr = v.as_array()?;
                        if arr.is_empty() {
                            None
                        } else {
                            Some((k.as_str(), arr))
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        step_groups.sort_by(|a, b| {
            let ta = a.1[0]["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0);
            let tb_v = b.1[0]["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0);
            tb_v.total_cmp(&ta)
        });

        if step_groups.len() >= 2 {
            let mut step_trace_counts: HashMap<&str, usize> = HashMap::new();
            for tr in traces {
                if tr["found"].as_bool() == Some(true) {
                    if let Some(st) = tr["step"].as_str() {
                        *step_trace_counts.entry(st).or_insert(0) += 1;
                    }
                }
            }
            let mut step_cards = String::new();
            for (step_name, spans) in &step_groups {
                let tr_cnt = step_trace_counts
                    .get(step_name)
                    .copied()
                    .unwrap_or_else(|| {
                        spans
                            .first()
                            .and_then(|s| s["trace_count"].as_u64())
                            .unwrap_or(1) as usize
                    });
                let top0 = &spans[0];
                let top_ms = fmt_val_1(&top0["total_ms_per_trace_avg"]);
                let top_sh = pct(top0["share_of_trace_avg"].as_f64());

                let mut primary_rows = String::new();
                let mut extra_rows = String::new();
                let mut extra_count: usize = 0;
                let mut extra_max_ms: f64 = 0.0;
                for (idx, sp) in spans.iter().take(15).enumerate() {
                    let sh = sp["share_of_trace_avg"].as_f64().unwrap_or(0.0);
                    let n1 = sp["n_plus_one_suspect"].as_bool().unwrap_or(false);
                    if idx < 3 || sh >= 0.02 || n1 {
                        primary_rows.push_str(&render_span_row(sp));
                    } else {
                        extra_rows.push_str(&render_span_row(sp));
                        extra_count += 1;
                        extra_max_ms =
                            extra_max_ms.max(sp["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0));
                    }
                }
                let extra_html = if extra_count > 0 {
                    format!(
                        r#"<details class="sub-details"><summary><span>{}</span><small>{}</small></summary><div class="pane"><table class="wrap"><thead>{}</thead><tbody>{extra_rows}</tbody></table></div></details>"#,
                        escape_html(&i18n::rpt_trace_step_more_summary(
                            step_name,
                            extra_count,
                            &fmt_1dp(Some(extra_max_ms)),
                            lang
                        )),
                        i18n::rpt("app_toggle", lang),
                        i18n::rpt("trace_cols", lang),
                    )
                } else {
                    String::new()
                };
                step_cards.push_str(&format!(
                    r#"<div class="step-trace-card">{}<div class="pane"><table class="wrap"><thead>{}</thead><tbody>{primary_rows}</tbody></table></div>{extra_html}</div>"#,
                    i18n::rpt_trace_step_hdr(&escape_html(step_name), tr_cnt, &top_ms, &top_sh, lang),
                    i18n::rpt("trace_cols", lang),
                ));
            }
            html.push_str(&format!(
                r#"<h2>{}</h2>{bar_html}{step_cards}"#,
                i18n::rpt("trace_heading", lang),
            ));
        } else {
            let mut primary_rows = String::new();
            let mut extra_rows = String::new();
            let mut extra_count: usize = 0;
            let mut extra_max_ms: f64 = 0.0;
            for (idx, sp) in top_spans.iter().take(15).enumerate() {
                let sh = sp["share_of_trace_avg"].as_f64().unwrap_or(0.0);
                let n1 = sp["n_plus_one_suspect"].as_bool().unwrap_or(false);
                if idx < 5 || sh >= 0.02 || n1 {
                    primary_rows.push_str(&render_span_row(sp));
                } else {
                    extra_rows.push_str(&render_span_row(sp));
                    extra_count += 1;
                    extra_max_ms =
                        extra_max_ms.max(sp["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0));
                }
            }
            let extra_html = if extra_count > 0 {
                format!(
                    r#"<details class="sub-details"><summary><span>{}</span><small>{}</small></summary><div class="pane"><table class="wrap"><thead>{}</thead><tbody>{extra_rows}</tbody></table></div></details>"#,
                    escape_html(&i18n::rpt_trace_more_spans_summary(
                        extra_count,
                        &fmt_1dp(Some(extra_max_ms)),
                        lang
                    )),
                    i18n::rpt("app_toggle", lang),
                    i18n::rpt("trace_cols", lang),
                )
            } else {
                String::new()
            };

            html.push_str(&format!(
                r#"<h2>{}</h2>{bar_html}<div class="pane"><table class="wrap"><thead>{}</thead><tbody>{primary_rows}</tbody></table></div>{extra_html}"#,
                i18n::rpt("trace_heading", lang),
                i18n::rpt("trace_cols", lang),
            ));
        }
    } else if backend_status == "unreachable" {
        html.push_str(&format!(
            r#"<h2>{}</h2><aside class="danger">{}</aside>"#,
            i18n::rpt("trace_heading", lang),
            escape_html(&i18n::rpt_trace_backend_unavailable(
                backend,
                queried,
                backend_error,
                lang
            )),
        ));
    } else if backend_status == "empty" && queried > 0 {
        html.push_str(&format!(
            r#"<h2>{}</h2><aside>{}</aside>"#,
            i18n::rpt("trace_heading", lang),
            escape_html(&i18n::rpt_traces_not_found(backend, queried, lang)),
        ));
    } else {
        html.push_str(&format!(
            r#"<h2>{}</h2><aside>{}</aside>"#,
            i18n::rpt("trace_samples_heading", lang),
            render_inline_code_html(i18n::rpt("trace_uncollected_note", lang)),
        ));
    }

    let sample_list = if !traces.is_empty() {
        traces
    } else {
        slow_traces
    };
    if !sample_list.is_empty() {
        let mut s_rows = String::new();
        let shown_cnt = sample_list.len().min(10);
        for tr in sample_list.iter().take(10) {
            let span_cnt = tr
                .get("span_count")
                .and_then(|v| v.as_u64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "—".into());
            let top_sp_html = match tr.get("top_span").and_then(|v| v.as_str()) {
                Some(s) if !s.is_empty() => format!(
                    r#"<code title="{}">{}</code>"#,
                    escape_html(s),
                    escape_html(&compact_top_span_label(s)),
                ),
                _ => "—".into(),
            };
            let status_txt = tr
                .get("status")
                .and_then(|v| v.as_i64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "—".into());
            let dur_txt = match tr.get("completion_ms").and_then(|v| v.as_f64()) {
                Some(comp) => {
                    let timed_out = tr
                        .get("timed_out")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let comp_lbl = i18n::rpt_trace_async_completion(comp, timed_out, lang);
                    format!("{} ({comp_lbl})", fmt_val_1(&tr["duration_ms"]))
                }
                None => fmt_val_1(&tr["duration_ms"]),
            };
            s_rows.push_str(&format!(
                r#"<tr><td><code>{}</code></td><td>{}</td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td><td>{top_sp_html}</td></tr>"#,
                escape_html(tr["trace_id"].as_str().unwrap_or("")),
                escape_html(tr["step"].as_str().unwrap_or("")),
                escape_html(&status_txt),
                escape_html(&dur_txt),
                fmt_val_1(&tr["ttfb_ms"]),
                escape_html(&span_cnt),
            ));
        }
        if !top_spans.is_empty()
            || backend_status == "unreachable"
            || (backend_status == "empty" && queried > 0)
        {
            html.push_str(&format!(
                r#"<details class="sub-details"><summary><span>{}</span><small>{}</small></summary><div class="pane"><table class="wrap trace-samples"><thead>{}</thead><tbody>{s_rows}</tbody></table></div></details>"#,
                escape_html(&i18n::rpt_trace_samples_summary(shown_cnt, lang)),
                i18n::rpt("app_toggle", lang),
                i18n::rpt("trace_samples_cols", lang),
            ));
            return (html, String::new());
        } else {
            let ref_html = format!(
                r#"<details class="sub-details"><summary><span>{}</span><small>{}</small></summary><aside style="margin:10px 0">{}</aside><div class="pane"><table class="wrap trace-samples"><thead>{}</thead><tbody>{s_rows}</tbody></table></div></details>"#,
                escape_html(&i18n::rpt_trace_uncollected_summary(shown_cnt, lang)),
                i18n::rpt("trace_uncollected_toggle", lang),
                render_inline_code_html(i18n::rpt("trace_uncollected_note", lang)),
                i18n::rpt("trace_samples_cols", lang),
            );
            return (String::new(), ref_html);
        }
    }

    if !top_spans.is_empty()
        || backend_status == "unreachable"
        || (backend_status == "empty" && queried > 0)
    {
        (html, String::new())
    } else {
        (String::new(), html)
    }
}

pub fn render_diagnosis(diagnosis: &Value, metrics: Option<&Value>) -> String {
    render_diagnosis_lang(diagnosis, metrics, Lang::En)
}

pub fn render_diagnosis_lang(diagnosis: &Value, metrics: Option<&Value>, lang: Lang) -> String {
    let target = &diagnosis["target"];
    let facts = &diagnosis["facts"];
    let criteria = &diagnosis["criteria"];
    let planned = &facts["planned"];
    let arrival = &facts["arrival"];
    let http = &facts["http"];
    let biz = &facts["business"];
    let lat = &facts["latency_ms"];
    let svc = &facts["service"];
    let deps = &facts["dependencies"];
    let rec = &facts["recovery"];
    let bound = diagnosis
        .get("capacity_lower_bound")
        .filter(|v| v.is_object());
    let empty_vec = Vec::new();
    let layers = diagnosis
        .get("layer_audit")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty_vec);
    let hyps = diagnosis
        .get("hypotheses")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty_vec);
    let retest = diagnosis
        .get("retest_plan")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty_vec);
    let ces = diagnosis
        .get("counterexamples")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty_vec);
    let gaps = diagnosis
        .get("gaps")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty_vec);

    let verdict = diagnosis["verdict"].as_str().unwrap_or("");
    let (v_label, v_tone) = i18n::diag_verdict_meta(verdict, lang);

    let load_win = &diagnosis["windows"]["load"];
    let win_text = fmt_local_window(
        load_win.get("started_unix").and_then(|v| v.as_i64()),
        load_win.get("ended_unix").and_then(|v| v.as_i64()),
        load_win
            .get("actual_duration_seconds")
            .and_then(|v| v.as_f64()),
        load_win.get("started_at").and_then(|v| v.as_str()),
        load_win.get("ended_at").and_then(|v| v.as_str()),
        lang,
    );

    let svc_cpu = &svc["metrics"]["cpu"];
    let svc_mem = &svc["metrics"]["memory"];
    let svc_cpu_ratio = svc_cpu.get("peak_ratio_of_limit").and_then(|v| v.as_f64());
    let svc_mem_ratio = svc_mem.get("peak_ratio_of_limit").and_then(|v| v.as_f64());
    let throttle_peak = svc
        .get("diagnostics")
        .and_then(|d| d.get("cpu_throttling_peak"))
        .and_then(|v| v.as_f64());

    let primary_hyp = pick_primary_hypothesis(hyps);
    let has_gen_hyp = hyps
        .iter()
        .any(|h| h["code"].as_str() == Some("GENERATOR_BOTTLENECK"));
    let (scale_title, scale_tone, scale_desc) =
        scaling_verdict(layers, svc_cpu_ratio, svc_mem_ratio, throttle_peak, lang);
    let max_p95_limit = criteria.get("max_p95_latency_ms").and_then(|v| v.as_f64());
    let p95_val = lat["p95"].as_f64();
    let p95_breached = matches!((max_p95_limit, p95_val), (Some(lim), Some(p)) if p > lim);

    let first_retest_reason = retest
        .first()
        .and_then(|r| r["reason"].as_str())
        .unwrap_or_else(|| i18n::rpt("diag_inc_next", lang));

    let (
        hero_tone,
        hero_kicker,
        hero_title,
        hero_desc,
        can_hold_val,
        can_hold_tone,
        can_hold_desc,
        next_step,
        hero_note,
    ) = if let Some(b) = bound {
        let b_rps = fmt_val(&b["requests_per_second"]);
        let b_p95 = fmt_val(&b["p95_latency_ms"]);
        let b_ok_rps = fmt_val(&b["business_ok_requests_per_second"]);
        let (title, desc, hold_desc) = i18n::rpt_hero_bound(
            &b_rps,
            &b_ok_rps,
            &pct(biz["request_success_rate"].as_f64()),
            &b_p95,
            lang,
        );
        let boundaries: Vec<&str> = b["boundaries"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        let note = if !boundaries.is_empty() {
            format!(
                r#"<div class="hero-note"><strong>{}</strong> {}</div>"#,
                i18n::rpt("diag_bound_scope", lang),
                escape_html(&boundaries.join(i18n::clause_sep(lang)))
            )
        } else {
            String::new()
        };
        (
            "ok",
            i18n::rpt("diag_hero_ok_kicker", lang).to_string(),
            title,
            desc,
            i18n::rpt("diag_hero_ok_hold", lang).to_string(),
            "ok",
            hold_desc,
            retest
                .first()
                .and_then(|r| r["reason"].as_str())
                .unwrap_or_else(|| i18n::rpt("diag_hero_ok_next", lang))
                .to_string(),
            note,
        )
    } else {
        let tone = if v_tone == "bad" || primary_hyp.is_some() {
            "bad"
        } else {
            "warn"
        };
        let (kicker, title, desc, next) = if let Some(ph) = primary_hyp {
            let code = ph["code"].as_str().unwrap_or("");
            let conf = i18n::conf_label(ph["confidence"].as_str().unwrap_or(""), lang);
            let (k, t) = i18n::rpt_hero_bn_hdr(conf, i18n::hyp_label(code, lang), lang);
            (
                k,
                t,
                ph["summary"].as_str().unwrap_or("").to_string(),
                i18n::hyp_next_step(code, lang)
                    .unwrap_or(first_retest_reason)
                    .to_string(),
            )
        } else if verdict == "invalid_measurement" {
            (
                i18n::rpt("diag_inv_kicker", lang).to_string(),
                i18n::rpt("diag_inv_title", lang).to_string(),
                i18n::rpt("diag_inv_desc", lang).to_string(),
                retest
                    .first()
                    .and_then(|r| r["reason"].as_str())
                    .unwrap_or_else(|| i18n::rpt("diag_inv_next", lang))
                    .to_string(),
            )
        } else {
            (
                i18n::rpt("diag_inc_kicker", lang).to_string(),
                i18n::rpt("diag_inc_title", lang).to_string(),
                i18n::rpt("diag_inc_desc", lang).to_string(),
                retest
                    .first()
                    .and_then(|r| r["reason"].as_str())
                    .unwrap_or_else(|| i18n::rpt("diag_inc_next", lang))
                    .to_string(),
            )
        };

        let (ch_val, ch_tone, ch_desc) = if p95_breached {
            let (v, d) = i18n::rpt_hero_hold_p95(
                &fmt_1dp(p95_val),
                &fmt_val_1(&arrival["steady_rps"]),
                &fmt_1dp(max_p95_limit),
                &pct(biz["request_success_rate"].as_f64()),
                http["failed_requests"].as_i64().unwrap_or(0),
                lang,
            );
            (v, "bad", d)
        } else if verdict == "threshold_breached" {
            (
                i18n::rpt("diag_breached_val", lang).to_string(),
                "bad",
                i18n::rpt_hero_hold_breach(
                    &fmt_val_1(&arrival["steady_rps"]),
                    &fmt_1dp(p95_val),
                    &pct(biz["request_success_rate"].as_f64()),
                    http["failed_requests"].as_i64().unwrap_or(0),
                    lang,
                ),
            )
        } else if verdict == "invalid_measurement" {
            (
                i18n::rpt("diag_inv_hold_val", lang).to_string(),
                "warn",
                i18n::rpt_hero_hold_inv(
                    &fmt_val_1(&planned["requests_per_second"]),
                    &fmt_val_1(&arrival["steady_rps"]),
                    &fmt_val(&arrival["peak_vus"]),
                    planned["max_concurrency"].as_i64().unwrap_or(0),
                    lang,
                ),
            )
        } else {
            (
                i18n::rpt("diag_inc_hold_val", lang).to_string(),
                "warn",
                i18n::rpt_hero_hold_inc(
                    &fmt_val_1(&arrival["steady_rps"]),
                    &fmt_1dp(p95_val),
                    lang,
                ),
            )
        };

        let note = if verdict == "invalid_measurement"
            && has_gen_hyp
            && primary_hyp.is_some_and(|p| p["code"].as_str() != Some("GENERATOR_BOTTLENECK"))
        {
            i18n::rpt_hero_inv_explainer(
                &fmt_num(p95_val),
                planned["max_concurrency"].as_i64().unwrap_or(0),
                arrival["dropped_iterations"].as_i64().unwrap_or(0),
                lang,
            )
        } else {
            String::new()
        };
        (
            tone, kicker, title, desc, ch_val, ch_tone, ch_desc, next, note,
        )
    };

    let next_hdr = if primary_hyp.is_some() {
        i18n::rpt("diag_next_bn", lang)
    } else {
        i18n::rpt("diag_next_gap", lang)
    };
    let hero = HeroView {
        tone: hero_tone,
        kicker: hero_kicker,
        title: hero_title,
        desc_html: render_inline_code_html(&hero_desc),
        q1: i18n::rpt("diag_q1", lang),
        can_hold_val,
        can_hold_tone,
        can_hold_desc,
        q2: i18n::rpt("diag_q2", lang),
        scale_title,
        scale_tone,
        scale_desc,
        q3: i18n::rpt("diag_q3", lang),
        next_hdr,
        next_step,
        note_html: hero_note,
    };

    let breakdown_html = render_latency_breakdown(facts, lang);
    let error_breakdown_html = render_error_breakdown_panel(facts, lang);
    let runtime_params = build_runtime_params(facts);
    let tuning_cards = build_tuning_cards(diagnosis, lang);
    let l3_html = render_l3_chain_panel(facts, lang);
    let (l2_strip_html, mut context_notice_html, l2_iso_details_html) =
        render_l2_lifecycle_parts(facts, lang);
    if let Some(wu) = facts.get("warmup").filter(|v| v.is_object()) {
        let converged = wu["converged"].as_bool().unwrap_or(false);
        let actual_s = wu["actual_seconds"].as_f64().unwrap_or(0.0);
        let reqs = wu["warmup_requests"].as_u64().unwrap_or(0);
        context_notice_html.push_str(&i18n::rpt_warmup_notice_html(
            converged, actual_s, reqs, lang,
        ));
    } else if let Some(cs) = facts.get("cold_start_hint").filter(|v| v.is_object()) {
        if cs["detected"].as_bool() == Some(true) {
            let open_ms = cs["opening_p95_ms"].as_f64().unwrap_or(0.0);
            let steady_ms = cs["steady_p95_ms"].as_f64().unwrap_or(0.0);
            let ratio = cs["ratio"].as_f64().unwrap_or(0.0);
            context_notice_html.push_str(&i18n::rpt_cold_start_notice_html(
                open_ms, steady_ms, ratio, lang,
            ));
        }
    }
    let by_step_html = render_by_step_panel(facts, max_p95_limit, lang);
    let (trace_main_html, trace_ref_html) = render_trace_breakdown_parts(facts, lang);

    let layer_html = if !layers.is_empty() {
        let mut focus_cards = String::new();
        let mut cleared_cards = String::new();
        let mut cleared_pills = String::new();
        let mut cleared_cnt = 0;
        let mut suspect_cnt = 0;
        for (idx, item) in layers.iter().enumerate() {
            let st_key = item["status"].as_str().unwrap_or("");
            let l_key = item["layer"].as_str().unwrap_or("");
            let l_label = i18n::layer_label(l_key, lang);
            let (st_text, st_tone) = i18n::layer_status_meta(st_key, lang);
            let sub_html = if l_key == "app_runtime_and_dependencies" {
                let ingress_q = facts["timing_shares"]["ingress_queued"]
                    .as_bool()
                    .unwrap_or(false);
                render_app_subchecks(facts, st_key == "suspect", ingress_q, lang)
            } else {
                String::new()
            };
            let wide_cls = if !sub_html.is_empty() { " wide" } else { "" };
            let layer_tag = i18n::rpt_layer_tag(idx + 1, lang);
            let card_html = format!(
                r#"<div class="layer-card {}{wide_cls}"><div class="layer-head"><div class="layer-title"><span class="layer-tag">{}</span>{}</div>{}</div><p class="layer-summary">{}</p><div class="layer-ev">{}</div>{sub_html}</div>"#,
                escape_html(st_key),
                escape_html(&layer_tag),
                escape_html(l_label),
                badge(st_text, st_tone),
                escape_html(item["summary"].as_str().unwrap_or("")),
                escape_html(item["evidence"].as_str().unwrap_or("")),
            );
            if st_key == "cleared" {
                cleared_cnt += 1;
                cleared_pills.push_str(&format!(
                    r#"<span class="cleared-pill" title="{}">{} · {}</span>"#,
                    escape_html(item["evidence"].as_str().unwrap_or("")),
                    escape_html(&layer_tag),
                    escape_html(l_label),
                ));
                cleared_cards.push_str(&card_html);
            } else {
                if st_key == "suspect" {
                    suspect_cnt += 1;
                }
                focus_cards.push_str(&card_html);
            }
        }
        let cleared_bar = if cleared_cnt > 0 {
            format!(
                r#"<details class="cleared-bar"><summary><div class="cleared-pills"><strong>{}</strong>{cleared_pills}</div><small>{}</small></summary><div class="layers-grid">{cleared_cards}</div></details>"#,
                escape_html(&i18n::rpt_layers_cleared_prefix(
                    cleared_cnt,
                    layers.len(),
                    lang
                )),
                i18n::rpt("layers_cleared_toggle", lang),
            )
        } else {
            String::new()
        };
        let focus_grid = if !focus_cards.is_empty() {
            format!(r#"<div class="layers-grid">{focus_cards}</div>"#)
        } else {
            String::new()
        };
        format!(
            r#"{}{cleared_bar}{focus_grid}"#,
            i18n::rpt_layers_heading(cleared_cnt, suspect_cnt, lang)
        )
    } else {
        String::new()
    };

    let deps_label = if deps["status"].as_str() == Some("observed") {
        i18n::rpt("kpi_deps_obs", lang)
    } else {
        i18n::rpt("kpi_deps_unobs", lang)
    };
    let rec_label = match rec.get("recovered").and_then(|v| v.as_bool()) {
        Some(true) => i18n::rpt("kpi_rec_yes", lang),
        Some(false) => i18n::rpt("kpi_rec_no", lang),
        None => i18n::rpt("kpi_rec_unobs", lang),
    };
    let p95_cls = if p95_breached {
        "bad"
    } else if bound.is_some() {
        "ok"
    } else {
        ""
    };
    let p95_cap_s = max_p95_limit.map(|l| fmt_1dp(Some(l)));
    let p95_cap = i18n::rpt_p95_cap(p95_cap_s.as_deref(), lang);
    let cpu_pct_s = svc_cpu_ratio.map(|r| pct(Some(r)));
    let cpu_pct_txt = i18n::rpt_cpu_cap_txt(cpu_pct_s.as_deref(), lang);
    let mem_pct_s = svc_mem_ratio.map(|r| pct(Some(r)));
    let mem_pct_txt = i18n::rpt_mem_txt(&fmt_val_1(&svc_mem["peak"]), mem_pct_s.as_deref(), lang);

    let cards = i18n::rpt_kpi_cards(
        &fmt_val_1(&planned["requests_per_second"]),
        &fmt_val_1(&arrival["steady_rps"]),
        &pct(arrival["arrival_ratio"].as_f64()),
        arrival["dropped_iterations"].as_i64().unwrap_or(0),
        &fmt_val(&arrival["peak_vus"]),
        planned["max_concurrency"].as_i64().unwrap_or(0),
        &pct(biz["request_success_rate"].as_f64()),
        &pct(biz["iteration_success_rate"].as_f64()),
        &pct(http["success_rate"].as_f64()),
        http["failed_requests"].as_i64().unwrap_or(0),
        &escape_html(&p95_cap),
        p95_cls,
        &fmt_1dp(p95_val),
        &fmt_val_1(&lat["p50"]),
        &fmt_val_1(&lat["p99"]),
        &fmt_val_1(&lat["max"]),
        lat["observed"].as_i64().unwrap_or(0),
        &escape_html(&cpu_pct_txt),
        &fmt_val(&svc_cpu["peak"]),
        &escape_html(&mem_pct_txt),
        deps_label,
        rec_label,
        lang,
    );

    let charts_html = if let Some(m) = metrics {
        if let Some(buckets) = m.get("buckets").and_then(|v| v.as_array()) {
            if buckets.len() >= 2 {
                let req_series: Vec<Option<f64>> = buckets
                    .iter()
                    .map(|b| Some(b["requests"].as_f64().unwrap_or(0.0)))
                    .collect();
                let lat_series: Vec<Option<f64>> = buckets
                    .iter()
                    .map(|b| b["latency_ms"]["p95"].as_f64())
                    .collect();
                format!(
                    r#"<h2>{}</h2><section><article><strong>{} <small>/ req/s</small></strong>{}<small>{}</small></article><article><strong>{} <small>/ ms</small></strong>{}<small>{}</small></article></section>"#,
                    i18n::rpt("charts_heading", lang),
                    i18n::rpt("charts_rps", lang),
                    chart_svg(&req_series),
                    i18n::rpt_buckets_note(buckets.len(), lang),
                    i18n::rpt("charts_p95", lang),
                    chart_svg(&lat_series),
                    i18n::rpt("charts_p95_note", lang),
                )
            } else {
                String::new()
            }
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let is_urgent = verdict != "verified_lower_bound";
    let action_card_cls = if is_urgent {
        "action-card urgent"
    } else {
        "action-card"
    };
    let tuning_cats: BTreeSet<&str> = diagnosis
        .get("tuning_recommendations")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t["category"].as_str())
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();

    let mut priority_actions: Vec<ActionItemView<'_>> = Vec::new();
    let mut followup_actions: Vec<ActionItemView<'_>> = Vec::new();
    for r in retest {
        let act_code = r["action"].as_str().unwrap_or("");
        // Deduplicate actions already surfaced as rich tuning lever cards right above.
        let duplicated_by_tuning = (act_code == "tune_async_worker_concurrency"
            && tuning_cats.contains("concurrency_sizing"))
            || (act_code == "fix_async_queue_fairness" && tuning_cats.contains("queue_scheduling"))
            || (act_code == "inspect_trace_spans" && tuning_cats.contains("batching_and_caching"));
        if duplicated_by_tuning {
            continue;
        }
        let is_followup = matches!(
            act_code,
            "increase_service_sampling"
                | "observe_dependencies"
                | "attach_dependency_series"
                | "verify_arrival_rate"
                | "align_comparable_conditions"
                | "collect_service_metrics"
                | "verify_recovery_window"
        );
        if is_followup && (!tuning_cards.is_empty() || !priority_actions.is_empty()) {
            followup_actions.push(ActionItemView {
                item_cls: "action-item",
                title: i18n::action_label(act_code, lang),
                tag_tone: "warn",
                tag_label: i18n::rpt("act_badge_followup", lang),
                desc_html: render_inline_code_html(r["reason"].as_str().unwrap_or("")),
            });
        } else {
            let is_primary = priority_actions.is_empty() && is_urgent;
            let (tag_label, tag_tone) = if is_primary {
                (i18n::rpt("act_badge_priority", lang), "bad")
            } else if priority_actions.is_empty() {
                (i18n::rpt("act_badge_next", lang), "ok")
            } else {
                (i18n::rpt("act_badge_followup", lang), "warn")
            };
            priority_actions.push(ActionItemView {
                item_cls: if is_primary {
                    "action-item primary"
                } else {
                    "action-item"
                },
                title: i18n::action_label(act_code, lang),
                tag_tone,
                tag_label,
                desc_html: render_inline_code_html(r["reason"].as_str().unwrap_or("")),
            });
        }
    }
    // Keep the visible priority list focused (at most 2 items); fold extra non-primary items.
    while priority_actions.len() > 2 {
        let extra = priority_actions.pop().unwrap();
        followup_actions.insert(0, extra);
    }
    let followup_summary = i18n::rpt_followup_actions_summary(followup_actions.len(), lang);

    let counterexamples: Vec<CounterexampleRow<'_>> = ces
        .iter()
        .map(|item| {
            let sev = item["severity"].as_str().unwrap_or("");
            let (sev_label, sev_tone) = i18n::severity_meta(sev, lang);
            CounterexampleRow {
                code: item["code"].as_str().unwrap_or("").to_string(),
                sev_tone,
                sev_label,
                message: item["message"].as_str().unwrap_or("").to_string(),
            }
        })
        .collect();

    let hypotheses: Vec<HypothesisItem<'_>> = hyps
        .iter()
        .map(|h| HypothesisItem {
            label: i18n::hyp_label(h["code"].as_str().unwrap_or(""), lang),
            confidence: i18n::conf_label(h["confidence"].as_str().unwrap_or(""), lang),
            summary_html: render_inline_code_html(h["summary"].as_str().unwrap_or("")),
        })
        .collect();

    let gap_strs: Vec<&str> = gaps.iter().filter_map(|v| v.as_str()).collect();
    let gaps_note = if !gap_strs.is_empty() {
        i18n::rpt_gaps_list(&escape_html(&gap_strs.join(i18n::list_sep(lang))), lang)
    } else {
        i18n::rpt("app_gaps_none", lang).into()
    };
    let appendix_open = verdict == "invalid_measurement" && primary_hyp.is_none();

    let status_lbl =
        i18n::exec_status_label(facts["execution_status"].as_str().unwrap_or(""), lang);
    let planned_load = i18n::rpt_planned_load_summary(
        &fmt_val_1(&planned["requests_per_second"]),
        planned["max_concurrency"].as_i64().unwrap_or(0),
        planned["duration_seconds"].as_i64(),
        facts
            .pointer("/write_lifecycle/drain/drain_timeout_seconds")
            .and_then(|v| v.as_i64()),
        lang,
    );
    let footer_meta = i18n::rpt_diag_footer_meta(
        target["revision"].as_str().unwrap_or("—"),
        diagnosis["run"].as_str().unwrap_or("unknown"),
        lang,
    );

    let diag_level = diagnosis
        .pointer("/facts/planned/level")
        .and_then(|v| v.as_str())
        .or_else(|| diagnosis.get("level").and_then(|v| v.as_str()))
        .map(|s| {
            if matches!(s, "L1" | "L2" | "L3") {
                s
            } else {
                "L1"
            }
        })
        .unwrap_or("L1");
    let service = target["service"].as_str().unwrap_or("").to_string();

    DiagnosisReportTemplate {
        html_lang: lang.html_lang(),
        title: format!(
            "{BRAND} · {} · {service}",
            i18n::diag_title_mid(diag_level, lang)
        ),
        brand: BRAND,
        level_label: i18n::diag_level_label(diag_level, lang),
        verdict_tone: v_tone,
        verdict_label: v_label,
        service,
        scenario: diagnosis["scenario"].as_str().unwrap_or("").to_string(),
        part1_title: i18n::rpt("part1_title", lang),
        part2_title: i18n::rpt("part2_title", lang),
        part3_title: i18n::rpt("part3_title", lang),
        part4_title: i18n::rpt("part4_title", lang),
        ctx_env_lbl: i18n::rpt("ctx_env_lbl", lang),
        ctx_status_lbl: i18n::rpt("ctx_status_lbl", lang),
        ctx_win_lbl: i18n::rpt("ctx_win_lbl", lang),
        ctx_load_lbl: i18n::rpt("ctx_load_lbl", lang),
        environment: target["environment"].as_str().unwrap_or("").to_string(),
        exec_status: status_lbl,
        window_text: win_text,
        planned_load,
        params_heading: i18n::rpt("diag_params_h", lang),
        runtime_params,
        context_notice_html,
        hero,
        kpi_cards_html: cards,
        l2_strip_html,
        l3_html,
        breakdown_html,
        error_breakdown_html,
        by_step_html,
        trace_main_html,
        layer_html,
        tuning_heading: i18n::rpt("diag_tuning_h", lang),
        tuning_sub: i18n::rpt("diag_tuning_sub", lang),
        tuning_target_lbl: i18n::rpt("tuning_target_lbl", lang),
        tuning_knobs_lbl: i18n::rpt("tuning_knobs_lbl", lang),
        tuning_guard_lbl: i18n::rpt("tuning_guard_lbl", lang),
        tuning_cards,
        retest_heading: i18n::rpt("retest_heading", lang),
        action_card_cls,
        priority_actions,
        followup_summary,
        followup_actions,
        charts_html,
        trace_ref_html,
        l2_iso_details_html,
        appendix_open,
        appendix_summary: i18n::rpt_appendix_summary(ces.len(), gaps.len(), hyps.len(), lang),
        appendix_toggle: i18n::rpt("app_toggle", lang),
        app_ce_h: i18n::rpt("app_ce_h", lang),
        app_ce_cols_html: i18n::rpt("app_ce_cols", lang),
        app_ce_empty_html: i18n::rpt("app_ce_empty", lang),
        counterexamples,
        gaps_note_html: gaps_note,
        app_hyp_h: i18n::rpt("app_hyp_h", lang),
        app_hyp_empty_html: i18n::rpt("app_hyp_empty", lang),
        hypotheses,
        footer_note: i18n::rpt("diag_footer", lang),
        footer_meta,
    }
    .render()
    .expect("Diagnosis askama template rendering must not fail")
}

pub fn render_comparison(comparison: &Value) -> String {
    render_comparison_lang(comparison, Lang::En)
}

pub fn render_comparison_lang(comparison: &Value, lang: Lang) -> String {
    let base = &comparison["baseline"];
    let cand = &comparison["candidate"];
    let comp = &comparison["comparability"];
    let comparable = comp["comparable"].as_bool().unwrap_or(false);
    let verdict = comparison["verdict"].as_str().unwrap_or("");
    let (v_label, v_tone) = i18n::compare_verdict_meta(verdict, lang);
    let kind_label = match comparison["comparison_kind"].as_str() {
        Some("same_revision_repeat") => i18n::rpt("cmp_kind_repeat", lang),
        Some("scaling_audit") => i18n::rpt("cmp_kind_scaling", lang),
        _ => i18n::rpt("cmp_kind_cross", lang),
    };

    let banner = if !comparable {
        let items: Vec<CompareBannerItem> = comp["blocking"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|i| CompareBannerItem {
                        code: i["code"].as_str().unwrap_or("").to_string(),
                        dimension: i18n::dim_label(i["dimension"].as_str().unwrap_or(""), lang)
                            .to_string(),
                        message: i["message"].as_str().unwrap_or("").to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        CompareBannerView {
            tone: "danger",
            heading: i18n::rpt("cmp_banner_nc", lang),
            items,
        }
    } else if matches!(verdict, "regressed" | "scaling_sublinear") {
        let items: Vec<CompareBannerItem> = comparison["regressions"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|r| CompareBannerItem {
                        code: r["code"].as_str().unwrap_or("").to_string(),
                        dimension: String::new(),
                        message: r["message"].as_str().unwrap_or("").to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let heading = if verdict == "scaling_sublinear" {
            i18n::rpt("cmp_banner_scale_bad", lang)
        } else {
            i18n::rpt("cmp_banner_reg", lang)
        };
        CompareBannerView {
            tone: "danger",
            heading,
            items,
        }
    } else if verdict == "scaling_linear" {
        CompareBannerView {
            tone: "ok",
            heading: i18n::rpt("cmp_banner_scale_ok", lang),
            items: Vec::new(),
        }
    } else {
        CompareBannerView {
            tone: "ok",
            heading: i18n::rpt("cmp_banner_ok", lang),
            items: Vec::new(),
        }
    };

    let scaling = comparison
        .get("scaling_audit")
        .filter(|v| v.is_object())
        .map(|sa| {
            let signals: Vec<CompareListItem> = sa["contention_signals"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .map(|s| CompareListItem {
                            code: s["code"].as_str().unwrap_or("").to_string(),
                            message: s["message"].as_str().unwrap_or("").to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            ScalingAuditView {
                heading: i18n::rpt("cmp_scale_h", lang),
                columns: vec![
                    TableCol {
                        label: i18n::rpt("cmp_scale_col_reps", lang).into(),
                        numeric: false,
                    },
                    TableCol {
                        label: i18n::rpt("cmp_scale_col_ratio", lang).into(),
                        numeric: true,
                    },
                    TableCol {
                        label: i18n::rpt("cmp_scale_col_gain", lang).into(),
                        numeric: true,
                    },
                    TableCol {
                        label: i18n::rpt("cmp_scale_col_eff", lang).into(),
                        numeric: true,
                    },
                    TableCol {
                        label: i18n::rpt("cmp_scale_col_p95", lang).into(),
                        numeric: true,
                    },
                    TableCol {
                        label: i18n::rpt("cmp_scale_col_cpu", lang).into(),
                        numeric: true,
                    },
                ],
                baseline_replicas: sa["baseline_replicas"].as_i64().unwrap_or(0),
                candidate_replicas: sa["candidate_replicas"].as_i64().unwrap_or(0),
                replica_ratio: format!("{:.2}x", sa["replica_ratio"].as_f64().unwrap_or(0.0)),
                throughput_gain: sa["throughput_gain"]
                    .as_f64()
                    .map(|v| format!("{v:.2}x"))
                    .unwrap_or_else(|| "—".into()),
                scaling_efficiency: sa["scaling_efficiency"]
                    .as_f64()
                    .map(|v| format!("{:.1}%", v * 100.0))
                    .unwrap_or_else(|| "—".into()),
                p95_amplification: sa["p95_amplification"]
                    .as_f64()
                    .map(|v| format!("{v:.2}x"))
                    .unwrap_or_else(|| "—".into()),
                cpu_efficiency_ratio: sa["cpu_efficiency_ratio"]
                    .as_f64()
                    .map(|v| format!("{:.1}%", v * 100.0))
                    .unwrap_or_else(|| "—".into()),
                signals,
            }
        });

    let caveats: Vec<CompareListItem> = comp["caveats"]
        .as_array()
        .map(|cavs| {
            cavs.iter()
                .map(|c| CompareListItem {
                    code: c["code"].as_str().unwrap_or("").to_string(),
                    message: c["message"].as_str().unwrap_or("").to_string(),
                })
                .collect()
        })
        .unwrap_or_default();

    let mut dim_rows = Vec::new();
    if let Some(dims) = comp["dimensions"].as_array() {
        for dim in dims {
            let st = dim["status"].as_str().unwrap_or("");
            let status_tone = match st {
                "ok" => "ok",
                "caveat" => "warn",
                "blocking" => "bad",
                _ => "",
            };
            let codes: Vec<&str> = dim["findings"]
                .as_array()
                .map(|a| a.iter().filter_map(|f| f["code"].as_str()).collect())
                .unwrap_or_default();
            let notes = if codes.is_empty() {
                i18n::rpt("cmp_dim_match", lang).to_string()
            } else {
                codes.join(i18n::clause_sep(lang))
            };
            dim_rows.push(CompareDimRow {
                dimension: i18n::dim_label(dim["dimension"].as_str().unwrap_or(""), lang),
                status: st.to_string(),
                status_tone,
                baseline: dim["baseline"].to_string(),
                candidate: dim["candidate"].to_string(),
                notes,
            });
        }
    }

    let mut deltas = Vec::new();
    for key in DELTA_KEYS {
        let Some(item) = comparison["deltas"].get(key) else {
            continue;
        };
        let ratio = match item["ratio_change"].as_f64() {
            Some(r) => format!("{:+.1}%", r * 100.0),
            None => "—".into(),
        };
        let delta = match item["delta"].as_f64() {
            Some(d) => format!(
                "{} {}",
                fmt_signed_delta(d),
                item["unit"].as_str().unwrap_or("")
            ),
            None => "—".into(),
        };
        let st = item["status"].as_str().unwrap_or("");
        let status_tone = match st {
            "improved" => "ok",
            "regressed" => "bad",
            "not_evaluated" => "warn",
            _ => "",
        };
        deltas.push(CompareDeltaRow {
            label: i18n::delta_label(key, lang),
            baseline: fmt_val(&item["baseline"]),
            candidate: fmt_val(&item["candidate"]),
            delta,
            ratio,
            status: st.to_string(),
            status_tone,
        });
    }

    let improvements: Vec<CompareListItem> = comparison["improvements"]
        .as_array()
        .map(|imps| {
            imps.iter()
                .map(|i| CompareListItem {
                    code: i["code"].as_str().unwrap_or("").to_string(),
                    message: i["message"].as_str().unwrap_or("").to_string(),
                })
                .collect()
        })
        .unwrap_or_default();

    let retest_items: Vec<CompareRetestItem> = comparison["retest_plan"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| CompareRetestItem {
                    action: r["action"].as_str().unwrap_or("").to_string(),
                    reason: r["reason"].as_str().unwrap_or("").to_string(),
                })
                .collect()
        })
        .unwrap_or_default();

    let ref_note = if !comparable {
        i18n::rpt("cmp_ref_nc_text", lang)
    } else {
        i18n::rpt("cmp_ref_ok_text", lang)
    };
    let subline = i18n::rpt_cmp_subline(
        base["target"]["environment"].as_str().unwrap_or(""),
        base["scenario"].as_str().unwrap_or(""),
        base["run"].as_str().unwrap_or("unknown"),
        base["verdict"].as_str().unwrap_or(""),
        cand["run"].as_str().unwrap_or("unknown"),
        cand["verdict"].as_str().unwrap_or(""),
        lang,
    );

    let cmp_level = comparison
        .get("level")
        .and_then(|v| v.as_str())
        .map(|s| if s == "L1.5" { "L1" } else { s })
        .unwrap_or("L1")
        .to_string();

    let param_changes: Vec<ParamChangeRow<'static>> = comparison
        .get("parameter_changes")
        .and_then(|v| v.as_array())
        .map(|pchanges| {
            pchanges
                .iter()
                .map(|item| {
                    let st = item["status"].as_str().unwrap_or("unchanged");
                    let (status_label, status_tone) = match st {
                        "changed" => (i18n::rpt("param_changed", lang), "warn"),
                        "added" => (i18n::rpt("param_added", lang), "ok"),
                        "removed" => (i18n::rpt("param_removed", lang), "bad"),
                        _ => (i18n::rpt("param_unchanged", lang), ""),
                    };
                    ParamChangeRow {
                        key: item["key"].as_str().unwrap_or("").to_string(),
                        baseline: item["baseline"].as_str().unwrap_or("—").to_string(),
                        candidate: item["candidate"].as_str().unwrap_or("—").to_string(),
                        status_tone,
                        status_label,
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let dim_columns = vec![
        TableCol {
            label: i18n::rpt("cmp_dim_col_dim", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("cmp_dim_col_status", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("cmp_dim_col_base", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("cmp_dim_col_cand", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("cmp_dim_col_notes", lang).into(),
            numeric: false,
        },
    ];
    let param_columns = vec![
        TableCol {
            label: i18n::rpt("cmp_param_col_key", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("cmp_dim_col_base", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("cmp_dim_col_cand", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("cmp_param_col_change", lang).into(),
            numeric: false,
        },
    ];
    let delta_columns = vec![
        TableCol {
            label: i18n::rpt("cmp_delta_col_metric", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("cmp_dim_col_base", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("cmp_dim_col_cand", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("cmp_delta_col_delta", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("cmp_delta_col_rel", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("cmp_dim_col_status", lang).into(),
            numeric: false,
        },
    ];

    let service = base["target"]["service"].as_str().unwrap_or("").to_string();

    ComparisonReportTemplate {
        html_lang: lang.html_lang(),
        title: format!(
            "{BRAND} · {} {} · {service}",
            cmp_level,
            i18n::rpt("cmp_title_mid", lang)
        ),
        brand: BRAND,
        cmp_level,
        kind_label,
        verdict_tone: v_tone,
        verdict_label: v_label,
        service,
        base_rev: base["target"]["revision"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        cand_rev: cand["target"]["revision"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        subline,
        banner,
        caveat_heading: i18n::rpt("cmp_caveat_hdr", lang),
        caveats,
        scaling,
        dim_heading: i18n::rpt("cmp_dim_h", lang),
        dim_columns,
        dim_rows,
        param_heading: i18n::rpt("cmp_param_h", lang),
        param_columns,
        param_changes,
        delta_heading: i18n::rpt("cmp_delta_h", lang),
        ref_note,
        delta_columns,
        deltas,
        imp_heading: i18n::rpt("cmp_imp_h", lang),
        imp_empty: i18n::rpt("cmp_imp_empty_text", lang),
        improvements,
        retest_heading: i18n::rpt("cmp_retest_h", lang),
        retest_items,
        footer_note: i18n::rpt("cmp_footer", lang),
    }
    .render()
    .expect("Comparison askama template rendering must not fail")
}

struct DiscoveryTierRow<'a> {
    tier: String,
    target_rps: String,
    achieved_rps: String,
    error_pct: String,
    p50_ms: String,
    p95_ms: String,
    p99_ms: String,
    host_cpu: String,
    pod_mem: String,
    health_tone: &'a str,
    health_label: &'a str,
    reason: &'a str,
}

struct SizingRow {
    profile: String,
    note: String,
    replicas: String,
    cpu_req: String,
    cpu_lim: String,
    mem_req: String,
    mem_lim: String,
    capacity: String,
}

#[derive(Template)]
#[template(path = "discovery.html")]
struct DiscoveryReportTemplate<'a> {
    html_lang: &'a str,
    title: String,
    brand: &'a str,
    level: String,
    subtitle: &'a str,
    status_tone: &'a str,
    status_label: &'a str,
    service: String,
    scenario: String,
    subline: String,
    hero_tone: &'a str,
    hero_kicker: &'a str,
    hero_title: String,
    hero_desc: String,
    card1_label: &'a str,
    card1_value: String,
    card1_detail: String,
    card2_label: &'a str,
    card2_tone: &'a str,
    card2_value: String,
    card2_detail: String,
    card3_label: &'a str,
    card3_value: String,
    card3_detail: String,
    disclosure_text: String,
    curves_heading: &'a str,
    throughput_chart_title: &'a str,
    throughput_svg: String,
    resource_chart_title: &'a str,
    resource_svg: String,
    sizing_heading: &'a str,
    sz_col_profile: &'a str,
    sz_col_replicas: &'a str,
    sz_col_cpu_req: &'a str,
    sz_col_cpu_lim: &'a str,
    sz_col_mem_req: &'a str,
    sz_col_mem_lim: &'a str,
    sz_col_capacity: &'a str,
    sizing_rows: Vec<SizingRow>,
    tiers_heading: &'a str,
    col_tier: &'a str,
    col_target_rps: &'a str,
    col_achieved_rps: &'a str,
    col_error_pct: &'a str,
    col_p50: &'a str,
    col_p95: &'a str,
    col_p99: &'a str,
    col_host_cpu: &'a str,
    col_pod_mem: &'a str,
    col_health: &'a str,
    col_reason: &'a str,
    tier_rows: Vec<DiscoveryTierRow<'a>>,
    footer_note: &'a str,
    discovery_id_label: &'a str,
    discovery_id: String,
}

fn build_discovery_throughput_svg(
    tiers: &[Value],
    sweet_tier: Option<u64>,
    knee_tier: Option<u64>,
    lang: Lang,
) -> String {
    let pts: Vec<(u64, f64, f64, f64)> = tiers
        .iter()
        .filter_map(|t| {
            let num = t["tier"].as_u64()?;
            let target = t["target_rps"].as_f64()?;
            let achieved = t["achieved_rps"].as_f64().unwrap_or(0.0);
            let p95 = t["p95_ms"].as_f64().unwrap_or(0.0);
            Some((num, target, achieved, p95))
        })
        .collect();
    if pts.is_empty() {
        return format!(
            "<p><small>{}</small></p>",
            escape_html(i18n::disc_rpt("no_data", lang))
        );
    }
    let w = 620.0_f64;
    let h = 240.0_f64;
    let pad_l = 48.0_f64;
    let pad_r = 52.0_f64;
    let pad_t = 24.0_f64;
    let pad_b = 34.0_f64;
    let plot_w = w - pad_l - pad_r;
    let plot_h = h - pad_t - pad_b;

    let max_rps = pts
        .iter()
        .map(|(_, t, a, _)| t.max(*a))
        .fold(1.0_f64, f64::max)
        * 1.1;
    let max_p95 = pts.iter().map(|(_, _, _, p)| *p).fold(1.0_f64, f64::max) * 1.15;
    let n = pts.len();
    let x_pos = |i: usize| -> f64 {
        if n == 1 {
            pad_l + plot_w / 2.0
        } else {
            pad_l + (i as f64 / (n - 1) as f64) * plot_w
        }
    };
    let y_rps = |v: f64| -> f64 { pad_t + plot_h * (1.0 - (v / max_rps).clamp(0.0, 1.0)) };
    let y_p95 = |v: f64| -> f64 { pad_t + plot_h * (1.0 - (v / max_p95).clamp(0.0, 1.0)) };

    let mut rps_poly = Vec::new();
    let mut p95_poly = Vec::new();
    let mut markers = String::new();
    let mut x_labels = String::new();

    for (i, &(tnum, target, ach, p95)) in pts.iter().enumerate() {
        let x = x_pos(i);
        let yr = y_rps(ach);
        let yp = y_p95(p95);
        rps_poly.push(format!("{x:.1},{yr:.1}"));
        p95_poly.push(format!("{x:.1},{yp:.1}"));
        let fill = if sweet_tier == Some(tnum) {
            "#0f8b7d"
        } else if knee_tier == Some(tnum) {
            "#c93b3b"
        } else {
            "#147a74"
        };
        let r = if sweet_tier == Some(tnum) || knee_tier == Some(tnum) {
            5.5
        } else {
            3.5
        };
        markers.push_str(&format!(
            "<circle cx=\"{x:.1}\" cy=\"{yr:.1}\" r=\"{r}\" fill=\"{fill}\" stroke=\"#fff\" stroke-width=\"1.5\"/>\
             <circle cx=\"{x:.1}\" cy=\"{yp:.1}\" r=\"3.2\" fill=\"#d2962c\"/>"
        ));
        if sweet_tier == Some(tnum) {
            markers.push_str(&format!(
                "<text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"10.5\" font-weight=\"700\" fill=\"#0b564e\">{}</text>",
                (yr - 10.0).max(12.0),
                escape_html(i18n::disc_rpt("legend_sweet", lang))
            ));
        } else if knee_tier == Some(tnum) {
            markers.push_str(&format!(
                "<text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"10.5\" font-weight=\"700\" fill=\"#8a1c1c\">{}</text>",
                (yr - 10.0).max(12.0),
                escape_html(i18n::disc_rpt("legend_knee", lang))
            ));
        }
        x_labels.push_str(&format!(
            "<text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"10.5\" fill=\"#51687a\">T{tnum} ({target:.0})</text>",
            h - 10.0
        ));
    }

    format!(
        "<svg viewBox=\"0 0 {w:.0} {h:.0}\" width=\"100%\" height=\"240\" role=\"img\">\
         <line x1=\"{pad_l:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#dce5ea\" stroke-width=\"1\"/>\
         <line x1=\"{pad_l:.1}\" y1=\"{pad_t:.1}\" x2=\"{pad_l:.1}\" y2=\"{:.1}\" stroke=\"#dce5ea\" stroke-width=\"1\"/>\
         <polyline fill=\"none\" stroke=\"#147a74\" stroke-width=\"2.5\" points=\"{}\"/>\
         <polyline fill=\"none\" stroke=\"#d2962c\" stroke-width=\"2\" stroke-dasharray=\"5 3\" points=\"{}\"/>\
         {markers}{x_labels}\
         <text x=\"{pad_l:.1}\" y=\"14\" font-size=\"10.5\" fill=\"#147a74\">max {max_rps:.0} rps</text>\
         <text x=\"{:.1}\" y=\"14\" text-anchor=\"end\" font-size=\"10.5\" fill=\"#9c6b15\">max {max_p95:.0} ms</text>\
         </svg>",
        pad_t + plot_h,
        w - pad_r,
        pad_t + plot_h,
        pad_t + plot_h,
        rps_poly.join(" "),
        p95_poly.join(" "),
        w - pad_r,
    )
}

fn build_discovery_resource_svg(tiers: &[Value], guards: &Value, lang: Lang) -> String {
    let has_any = tiers
        .iter()
        .any(|t| t["peak_host_cpu_ratio"].is_number() || t["peak_pod_memory_ratio"].is_number());
    if !has_any || tiers.is_empty() {
        return format!(
            "<p><small>{}</small></p>",
            escape_html(i18n::disc_rpt("no_data", lang))
        );
    }
    let w = 620.0_f64;
    let h = 240.0_f64;
    let pad_l = 48.0_f64;
    let pad_r = 36.0_f64;
    let pad_t = 24.0_f64;
    let pad_b = 34.0_f64;
    let plot_w = w - pad_l - pad_r;
    let plot_h = h - pad_t - pad_b;
    let n = tiers.len();
    let x_pos = |i: usize| -> f64 {
        if n == 1 {
            pad_l + plot_w / 2.0
        } else {
            pad_l + (i as f64 / (n - 1) as f64) * plot_w
        }
    };
    let y_pct = |ratio: f64| -> f64 { pad_t + plot_h * (1.0 - ratio.clamp(0.0, 1.0)) };

    let mut host_pts = Vec::new();
    let mut mem_pts = Vec::new();
    let mut markers = String::new();
    let mut x_labels = String::new();

    for (i, t) in tiers.iter().enumerate() {
        let tnum = t["tier"].as_u64().unwrap_or((i + 1) as u64);
        let target = t["target_rps"].as_f64().unwrap_or(0.0);
        let x = x_pos(i);
        if let Some(hc) = t["peak_host_cpu_ratio"].as_f64() {
            let y = y_pct(hc);
            host_pts.push(format!("{x:.1},{y:.1}"));
            markers.push_str(&format!(
                "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"4\" fill=\"#c93b3b\" stroke=\"#fff\" stroke-width=\"1.2\"/>"
            ));
        }
        if let Some(pm) = t["peak_pod_memory_ratio"].as_f64() {
            let y = y_pct(pm);
            mem_pts.push(format!("{x:.1},{y:.1}"));
            markers.push_str(&format!(
                "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"3.5\" fill=\"#3b5ccc\"/>"
            ));
        }
        x_labels.push_str(&format!(
            "<text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"10.5\" fill=\"#51687a\">T{tnum} ({target:.0})</text>",
            h - 10.0
        ));
    }

    let mut guard_lines = String::new();
    if let Some(max_h) = guards["max_host_cpu_ratio"].as_f64() {
        let y = y_pct(max_h);
        guard_lines.push_str(&format!(
            "<line x1=\"{pad_l:.1}\" y1=\"{y:.1}\" x2=\"{:.1}\" y2=\"{y:.1}\" stroke=\"#c93b3b\" stroke-width=\"1.4\" stroke-dasharray=\"6 4\"/>\
             <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" font-size=\"10\" fill=\"#8a1c1c\">{} {:.0}%</text>",
            w - pad_r,
            w - pad_r,
            (y - 4.0).max(12.0),
            escape_html(i18n::disc_rpt("legend_guard", lang)),
            max_h * 100.0,
        ));
    }
    if let Some(max_m) = guards["max_pod_memory_ratio"].as_f64() {
        let y = y_pct(max_m);
        guard_lines.push_str(&format!(
            "<line x1=\"{pad_l:.1}\" y1=\"{y:.1}\" x2=\"{:.1}\" y2=\"{y:.1}\" stroke=\"#3b5ccc\" stroke-width=\"1.2\" stroke-dasharray=\"3 4\"/>",
            w - pad_r
        ));
    }

    let host_poly = if host_pts.is_empty() {
        String::new()
    } else {
        format!(
            "<polyline fill=\"none\" stroke=\"#c93b3b\" stroke-width=\"2.4\" points=\"{}\"/>",
            host_pts.join(" ")
        )
    };
    let mem_poly = if mem_pts.is_empty() {
        String::new()
    } else {
        format!(
            "<polyline fill=\"none\" stroke=\"#3b5ccc\" stroke-width=\"2\" points=\"{}\"/>",
            mem_pts.join(" ")
        )
    };

    format!(
        "<svg viewBox=\"0 0 {w:.0} {h:.0}\" width=\"100%\" height=\"240\" role=\"img\">\
         <line x1=\"{pad_l:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#dce5ea\" stroke-width=\"1\"/>\
         <line x1=\"{pad_l:.1}\" y1=\"{pad_t:.1}\" x2=\"{pad_l:.1}\" y2=\"{:.1}\" stroke=\"#dce5ea\" stroke-width=\"1\"/>\
         {guard_lines}{host_poly}{mem_poly}{markers}{x_labels}\
         <text x=\"{pad_l:.1}\" y=\"14\" font-size=\"10.5\" fill=\"#51687a\">100%</text>\
         <text x=\"{pad_l:.1}\" y=\"{:.1}\" font-size=\"10.5\" fill=\"#51687a\">0%</text>\
         </svg>",
        pad_t + plot_h,
        w - pad_r,
        pad_t + plot_h,
        pad_t + plot_h,
        pad_t + plot_h - 4.0,
    )
}

pub fn render_discovery(doc: &Value) -> String {
    render_discovery_lang(doc, Lang::En)
}

pub fn render_discovery_lang(doc: &Value, lang: Lang) -> String {
    let target = &doc["target"];
    let service = target["service"].as_str().unwrap_or("unknown").to_string();
    let env = target["environment"].as_str().unwrap_or("unknown");
    let rev = target["revision"].as_str().unwrap_or("unknown");
    let scenario = doc["scenario"].as_str().unwrap_or("unknown").to_string();
    let level = doc["level"].as_str().unwrap_or("L1").to_string();
    let status = doc["status"].as_str().unwrap_or("completed");
    let stop_reason = doc["stop_reason"].as_str().unwrap_or("completed_all_tiers");

    let (status_tone, hero_tone) = match status {
        "knee_detected" => ("ok", "ok"),
        "ceiling_not_reached" => ("warn", "warn"),
        "breached_at_first_tier" => ("bad", "bad"),
        _ => ("", ""),
    };
    let status_label = i18n::discover_status_label(status, lang);

    let sweet = doc.get("sweet_spot").filter(|v| v.is_object());
    let knee = doc.get("saturation_knee").filter(|v| v.is_object());
    let sizing = &doc["sizing_basis"];
    let tiers = doc["tiers"].as_array().cloned().unwrap_or_default();

    let (card1_value, card1_detail) = match sweet {
        Some(ss) => (
            format!("{:.1} req/s", ss["achieved_rps"].as_f64().unwrap_or(0.0)),
            format!(
                "T{} · P95 {:.1} ms",
                ss["tier"].as_u64().unwrap_or(0),
                ss["p95_ms"].as_f64().unwrap_or(0.0)
            ),
        ),
        None => (i18n::disc_rpt("none", lang).into(), "—".into()),
    };

    let (card2_tone, card2_value, card2_detail) = match knee {
        Some(kn) => (
            if kn["health"].as_str() == Some("breached") {
                "bad"
            } else {
                "warn"
            },
            format!(
                "T{} ({:.0} req/s)",
                kn["tier"].as_u64().unwrap_or(0),
                kn["target_rps"].as_f64().unwrap_or(0.0)
            ),
            i18n::discover_reason_label(kn["knee_reason"].as_str().unwrap_or(stop_reason), lang)
                .to_string(),
        ),
        None => ("ok", i18n::disc_rpt("none", lang).into(), "—".into()),
    };

    let http_qps = sizing["throughput_mapping"]["http_qps"].as_f64();
    let biz_tps = sizing["throughput_mapping"]["business_tps"].as_f64();
    let single_rps = sizing["single_replica_sweet_spot_rps"].as_f64();
    let card3_value = match (http_qps, biz_tps) {
        (Some(q), Some(t)) => format!("{q:.1} QPS / {t:.1} TPS"),
        _ => "—".into(),
    };
    let card3_detail = match single_rps {
        Some(sr) => format!("1 pod ≈ {sr:.1} req/s"),
        None => "—".into(),
    };

    let disclosure_text = sizing["mocked_dependencies"]
        .as_array()
        .filter(|a| !a.is_empty())
        .map(|arr| {
            let names: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
            format!(
                "{}{}{}",
                i18n::disc_rpt("disclosure_prefix", lang),
                names.join(", "),
                i18n::disc_rpt("disclosure_suffix", lang),
            )
        })
        .unwrap_or_default();

    let fmt_opt_f = |v: &Value, decimals: usize, suffix: &str| -> String {
        v.as_f64()
            .map(|n| format!("{n:.decimals$}{suffix}"))
            .unwrap_or_else(|| "—".into())
    };
    let fmt_opt_pct = |v: &Value| -> String {
        v.as_f64()
            .map(|n| format!("{:.1}%", n * 100.0))
            .unwrap_or_else(|| "—".into())
    };

    let tier_rows: Vec<DiscoveryTierRow<'static>> = tiers
        .iter()
        .map(|t| {
            let h = t["health"].as_str().unwrap_or("unknown");
            let h_tone = match h {
                "healthy" => "ok",
                "degraded" => "warn",
                "breached" => "bad",
                _ => "",
            };
            DiscoveryTierRow {
                tier: t["tier"].as_u64().unwrap_or(0).to_string(),
                target_rps: fmt_opt_f(&t["target_rps"], 1, ""),
                achieved_rps: fmt_opt_f(&t["achieved_rps"], 1, ""),
                error_pct: t["error_rate"]
                    .as_f64()
                    .map(|v| format!("{:.2}%", v * 100.0))
                    .unwrap_or_else(|| "—".into()),
                p50_ms: fmt_opt_f(&t["p50_ms"], 1, ""),
                p95_ms: fmt_opt_f(&t["p95_ms"], 1, ""),
                p99_ms: fmt_opt_f(&t["p99_ms"], 1, ""),
                host_cpu: fmt_opt_pct(&t["peak_host_cpu_ratio"]),
                pod_mem: fmt_opt_pct(&t["peak_pod_memory_ratio"]),
                health_tone: h_tone,
                health_label: i18n::discover_tier_health_label(h, lang),
                reason: t["knee_reason"]
                    .as_str()
                    .map(|r| i18n::discover_reason_label(r, lang))
                    .unwrap_or("—"),
            }
        })
        .collect();

    let mut sizing_rows = Vec::new();
    let obs_reps = sizing["observed_replicas"].as_i64().unwrap_or(1);
    sizing_rows.push(SizingRow {
        profile: i18n::disc_rpt("sz_single", lang).into(),
        note: i18n::disc_rpt("sz_single_note", lang).into(),
        replicas: format!("{obs_reps}"),
        cpu_req: fmt_opt_f(&sizing["observed_peaks"]["pod_cpu_cores"], 2, " vCPU"),
        cpu_lim: fmt_opt_f(&sizing["limits_per_replica"]["cpu"], 2, " vCPU"),
        mem_req: fmt_opt_f(&sizing["observed_peaks"]["pod_memory_mib"], 0, " MiB"),
        mem_lim: fmt_opt_f(&sizing["limits_per_replica"]["memory"], 0, " MiB"),
        capacity: fmt_opt_f(&sizing["single_replica_sweet_spot_rps"], 1, " req/s"),
    });
    if let Some(ha) = sizing
        .get("recommended_ha_baseline")
        .filter(|v| v.is_object())
    {
        sizing_rows.push(SizingRow {
            profile: i18n::disc_rpt("sz_ha", lang).into(),
            note: i18n::disc_rpt("sz_ha_note", lang).into(),
            replicas: ha["replicas"].as_i64().unwrap_or(2).to_string(),
            cpu_req: fmt_opt_f(&ha["cpu_request_cores"], 2, " vCPU"),
            cpu_lim: fmt_opt_f(&ha["cpu_limit_cores"], 2, " vCPU"),
            mem_req: format!("{} MiB", ha["memory_request_mib"].as_i64().unwrap_or(512)),
            mem_lim: format!("{} MiB", ha["memory_limit_mib"].as_i64().unwrap_or(1024)),
            capacity: fmt_opt_f(&ha["estimated_cluster_sweet_spot_rps"], 1, " req/s"),
        });
    }
    if let Some(hpa) = sizing.get("recommended_hpa_peak").filter(|v| v.is_object()) {
        let ha = &sizing["recommended_ha_baseline"];
        sizing_rows.push(SizingRow {
            profile: i18n::disc_rpt("sz_hpa", lang).into(),
            note: format!(
                "{} ({}%)",
                i18n::disc_rpt("sz_hpa_note", lang),
                hpa["target_cpu_utilization_pct"].as_i64().unwrap_or(65)
            ),
            replicas: format!(
                "{}–{}",
                hpa["min_replicas"].as_i64().unwrap_or(2),
                hpa["max_replicas"].as_i64().unwrap_or(4)
            ),
            cpu_req: fmt_opt_f(&ha["cpu_request_cores"], 2, " vCPU"),
            cpu_lim: fmt_opt_f(&ha["cpu_limit_cores"], 2, " vCPU"),
            mem_req: format!("{} MiB", ha["memory_request_mib"].as_i64().unwrap_or(512)),
            mem_lim: format!("{} MiB", ha["memory_limit_mib"].as_i64().unwrap_or(1024)),
            capacity: fmt_opt_f(&hpa["estimated_peak_envelope_rps"], 1, " req/s"),
        });
    }

    let sweet_tier = sweet.and_then(|s| s["tier"].as_u64());
    let knee_tier = knee.and_then(|k| k["tier"].as_u64());
    let throughput_svg = build_discovery_throughput_svg(&tiers, sweet_tier, knee_tier, lang);
    let resource_svg = build_discovery_resource_svg(&tiers, &doc["guards"], lang);

    DiscoveryReportTemplate {
        html_lang: lang.html_lang(),
        title: format!(
            "{BRAND} · {level} · {} · {service}",
            i18n::disc_rpt("subtitle", lang)
        ),
        brand: BRAND,
        level,
        subtitle: i18n::disc_rpt("subtitle", lang),
        status_tone,
        status_label,
        service,
        scenario,
        subline: format!(
            "{env} · {rev} · {}",
            i18n::discover_reason_label(stop_reason, lang)
        ),
        hero_tone,
        hero_kicker: i18n::disc_rpt("hero_kicker", lang),
        hero_title: format!("{status_label} — {card1_value}"),
        hero_desc: i18n::discover_reason_label(stop_reason, lang).to_string(),
        card1_label: i18n::disc_rpt("card1_label", lang),
        card1_value,
        card1_detail,
        card2_label: i18n::disc_rpt("card2_label", lang),
        card2_tone,
        card2_value,
        card2_detail,
        card3_label: i18n::disc_rpt("card3_label", lang),
        card3_value,
        card3_detail,
        disclosure_text,
        curves_heading: i18n::disc_rpt("curves_h", lang),
        throughput_chart_title: i18n::disc_rpt("tp_chart_h", lang),
        throughput_svg,
        resource_chart_title: i18n::disc_rpt("res_chart_h", lang),
        resource_svg,
        sizing_heading: i18n::disc_rpt("sizing_h", lang),
        sz_col_profile: i18n::disc_rpt("sz_profile", lang),
        sz_col_replicas: i18n::disc_rpt("sz_replicas", lang),
        sz_col_cpu_req: i18n::disc_rpt("sz_cpu_req", lang),
        sz_col_cpu_lim: i18n::disc_rpt("sz_cpu_lim", lang),
        sz_col_mem_req: i18n::disc_rpt("sz_mem_req", lang),
        sz_col_mem_lim: i18n::disc_rpt("sz_mem_lim", lang),
        sz_col_capacity: i18n::disc_rpt("sz_capacity", lang),
        sizing_rows,
        tiers_heading: i18n::disc_rpt("tiers_h", lang),
        col_tier: i18n::disc_rpt("col_tier", lang),
        col_target_rps: i18n::disc_rpt("col_target_rps", lang),
        col_achieved_rps: i18n::disc_rpt("col_achieved_rps", lang),
        col_error_pct: i18n::disc_rpt("col_error_pct", lang),
        col_p50: i18n::disc_rpt("col_p50", lang),
        col_p95: i18n::disc_rpt("col_p95", lang),
        col_p99: i18n::disc_rpt("col_p99", lang),
        col_host_cpu: i18n::disc_rpt("col_host_cpu", lang),
        col_pod_mem: i18n::disc_rpt("col_pod_mem", lang),
        col_health: i18n::disc_rpt("col_health", lang),
        col_reason: i18n::disc_rpt("col_reason", lang),
        tier_rows,
        footer_note: i18n::disc_rpt("footer", lang),
        discovery_id_label: i18n::disc_rpt("disc_id", lang),
        discovery_id: doc["discovery_id"]
            .as_str()
            .unwrap_or("unknown")
            .to_string(),
    }
    .render()
    .expect("Discovery askama template rendering must not fail")
}
