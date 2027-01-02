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
    note_title: &'a str,
    note_body: String,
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

struct ContextNoticeView {
    tone: &'static str,
    title: String,
    body: String,
}

struct DiagKpiCardView<'a> {
    title: &'a str,
    subtitle: String,
    value: String,
    unit: &'a str,
    value_class: &'a str,
    sub_left: String,
    sub_right: String,
}

struct BadgeView<'a> {
    tone: &'a str,
    label: &'a str,
}

struct L2StagePillView<'a> {
    title: &'a str,
    extra_cls: &'a str,
    status_tone: &'a str,
    status_label: &'a str,
    detail: String,
}

struct L2IsoRowView<'a> {
    domain: String,
    mode_tone: &'a str,
    mode_label: String,
}

struct L2LifecycleView<'a> {
    heading: &'a str,
    pills: Vec<L2StagePillView<'a>>,
    fairness_warn_title: &'a str,
    fairness_warn_body: String,
    iso_summary: String,
    iso_toggle: &'a str,
    iso_columns: Vec<TableCol>,
    iso_rows: Vec<L2IsoRowView<'a>>,
}

struct L3BarSegment {
    width_pct: String,
    color: &'static str,
    label: String,
    service: String,
    kind: String,
    p95_ms: String,
    share_pct: String,
}

struct L3HopRow<'a> {
    service: String,
    kind: String,
    is_bottleneck: bool,
    mode_tone: &'a str,
    mode_label: String,
    observed_hops: i64,
    p50_ms: String,
    p95_ms: String,
    share: String,
    error_count: i64,
}

struct LabelValueItem<'a> {
    label: &'a str,
    value: i64,
}

struct L3ChainView<'a> {
    heading: &'a str,
    bar_title: String,
    bar_subtitle: String,
    bar_segments: Vec<L3BarSegment>,
    hop_columns: Vec<TableCol>,
    empty_hops_text: &'a str,
    bn_badge: &'a str,
    hops: Vec<L3HopRow<'a>>,
    resil_heading: &'a str,
    late_probe_label: &'a str,
    late_probe_text: String,
    resil_metrics: Vec<LabelValueItem<'a>>,
    disclosure_title: &'a str,
    disclosures: Vec<String>,
}

struct LatencySegView {
    cls: &'static str,
    width_pct: String,
    label: String,
}

struct LatencyBreakdownView<'a> {
    heading: &'a str,
    bar_title: String,
    bar_subtitle: String,
    segments: Vec<LatencySegView>,
    conn_lbl: &'a str,
    conn_ms: String,
    conn_pct: String,
    ttfb_lbl: &'a str,
    ttfb_ms: String,
    ttfb_pct: String,
    recv_lbl: &'a str,
    recv_ms: String,
    recv_pct: String,
    norm_note: &'a str,
    server_note_text: String,
    server_note_warn: bool,
}

struct ErrorBreakdownRow {
    code: String,
    count: u64,
    sample: String,
}

struct ErrorBreakdownView<'a> {
    heading: &'a str,
    columns: Vec<TableCol>,
    rows: Vec<ErrorBreakdownRow>,
}

struct ByStepRow<'a> {
    name: String,
    badges: Vec<BadgeView<'a>>,
    requests: i64,
    share: String,
    biz_rate: String,
    http_failed: i64,
    p50_ms: String,
    p95_ms: String,
    ttfb_p95_ms: String,
}

struct ByStepView<'a> {
    heading: &'a str,
    subtitle: String,
    columns: Vec<TableCol>,
    rows: Vec<ByStepRow<'a>>,
}

struct TrendChartCard<'a> {
    title: &'a str,
    unit: &'a str,
    svg: String,
    note: String,
}

struct TrendChartsView<'a> {
    heading: &'a str,
    cards: Vec<TrendChartCard<'a>>,
}

struct LayerCardView<'a> {
    status_key: String,
    wide: bool,
    tag: String,
    label: &'a str,
    status_tone: &'a str,
    status_label: &'a str,
    summary: String,
    evidence: String,
    subchecks: Vec<i18n::SubcheckEntry>,
}

struct LayerAuditView<'a> {
    heading: &'a str,
    subtitle: String,
    cleared_prefix: String,
    cleared_toggle: &'a str,
    cleared_cards: Vec<LayerCardView<'a>>,
    focus_cards: Vec<LayerCardView<'a>>,
}

struct TraceBarSegView<'a> {
    width_pct: String,
    color: &'static str,
    operation: String,
    short_label: String,
    compact_op: String,
    kind_label: &'a str,
    total_ms: String,
    share_pct: String,
}

struct TraceSpanRowView<'a> {
    operation: String,
    n_plus_one: bool,
    peer: String,
    kind_tone: &'a str,
    kind_label: &'a str,
    avg_calls: String,
    p50_ms: String,
    p95_ms: String,
    total_ms: String,
    share: String,
}

struct TraceStepGroupView<'a> {
    step_prefix: &'a str,
    step_name: String,
    count_badge: String,
    top_summary: String,
    primary_rows: Vec<TraceSpanRowView<'a>>,
    extra_summary: String,
    extra_rows: Vec<TraceSpanRowView<'a>>,
}

struct TraceSampleRowView {
    trace_id: String,
    step: String,
    status: String,
    duration: String,
    ttfb: String,
    span_count: String,
    top_span: String,
    top_span_compact: String,
}

struct TraceMainView<'a> {
    heading: &'a str,
    notice_danger: bool,
    notice_text: String,
    bar_title: &'a str,
    bar_subtitle: String,
    bar_segments: Vec<TraceBarSegView<'a>>,
    span_columns: Vec<TableCol>,
    n1_badge: &'a str,
    toggle_label: &'a str,
    step_groups: Vec<TraceStepGroupView<'a>>,
    flat_primary_rows: Vec<TraceSpanRowView<'a>>,
    flat_extra_summary: String,
    flat_extra_rows: Vec<TraceSpanRowView<'a>>,
    samples_summary: String,
    sample_columns: Vec<TableCol>,
    sample_rows: Vec<TraceSampleRowView>,
}

struct TraceRefView<'a> {
    standalone_heading: &'a str,
    summary: String,
    toggle: &'a str,
    note_html: String,
    sample_columns: Vec<TableCol>,
    sample_rows: Vec<TraceSampleRowView>,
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
    context_notices: Vec<ContextNoticeView>,
    hero: HeroView<'a>,
    kpi_cards: Vec<DiagKpiCardView<'a>>,
    l2_lifecycle: Option<L2LifecycleView<'a>>,
    l3_chain: Option<L3ChainView<'a>>,
    layer_audit: Option<LayerAuditView<'a>>,
    latency_breakdown: Option<LatencyBreakdownView<'a>>,
    error_breakdown: Option<ErrorBreakdownView<'a>>,
    by_step: Option<ByStepView<'a>>,
    trace_main: Option<TraceMainView<'a>>,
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
    trend_charts: Option<TrendChartsView<'a>>,
    trace_ref: Option<TraceRefView<'a>>,
    appendix_open: bool,
    appendix_summary: String,
    appendix_toggle: &'a str,
    app_ce_h: &'a str,
    app_ce_columns: Vec<TableCol>,
    app_ce_empty: &'a str,
    counterexamples: Vec<CounterexampleRow<'a>>,
    gaps_note: String,
    app_hyp_h: &'a str,
    app_hyp_empty: &'a str,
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
    subline_top: String,
    subline_runs: String,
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

fn build_latency_breakdown(facts: &Value, lang: Lang) -> Option<LatencyBreakdownView<'static>> {
    let shares = &facts["timing_shares"];
    let ttfb_share = shares["ttfb_share"].as_f64();
    let conn_share = shares["connect_tls_share"].as_f64();
    let recv_share = shares["receiving_share"].as_f64();
    if ttfb_share.is_none() && conn_share.is_none() && recv_share.is_none() {
        return None;
    }
    let lat = &facts["latency_ms"];
    let c_val = conn_share.unwrap_or(0.0).max(0.0);
    let t_val = ttfb_share.unwrap_or(0.0).max(0.0);
    let r_val = recv_share.unwrap_or(0.0).max(0.0);
    let total = c_val + t_val + r_val;
    if total <= 0.0 {
        return None;
    }
    let c_w = c_val / total * 100.0;
    let t_w = t_val / total * 100.0;
    let r_w = r_val / total * 100.0;

    let mut segments = Vec::new();
    if c_w > 0.0 {
        segments.push(LatencySegView {
            cls: "conn",
            width_pct: format!("{c_w:.2}"),
            label: i18n::rpt_lat_seg_lbl("conn", c_w, lang),
        });
    }
    if t_w > 0.0 {
        segments.push(LatencySegView {
            cls: "ttfb",
            width_pct: format!("{t_w:.2}"),
            label: i18n::rpt_lat_seg_lbl("ttfb", t_w, lang),
        });
    }
    if r_w > 0.0 {
        segments.push(LatencySegView {
            cls: "recv",
            width_pct: format!("{r_w:.2}"),
            label: i18n::rpt_lat_seg_lbl("recv", r_w, lang),
        });
    }

    let srv_avg = facts["service"]
        .get("diagnostics")
        .and_then(|d| d.get("server_http_avg_ms_peak"))
        .and_then(|v| v.as_f64());
    let ttfb_p50 = shares["ttfb_p50_ms"].as_f64();
    let ttfb_ms = shares["ttfb_p95_ms"].as_f64();
    let is_ingress_queued = shares["ingress_queued"].as_bool().unwrap_or(false);
    let server_note_text = match (srv_avg, ttfb_p50, ttfb_ms) {
        (Some(sa), Some(p50), Some(p95)) => i18n::rpt_server_cmp_note_text(
            is_ingress_queued,
            &fmt_1dp(Some(sa)),
            &fmt_1dp(Some(p50)),
            &fmt_1dp(Some(p95)),
            lang,
        ),
        (Some(sa), None, Some(p95)) => i18n::rpt_server_cmp_note_text(
            is_ingress_queued,
            &fmt_1dp(Some(sa)),
            "",
            &fmt_1dp(Some(p95)),
            lang,
        ),
        _ => String::new(),
    };
    let (bar_title, bar_subtitle) = i18n::rpt_lat_bar_parts(
        &fmt_val_1(&lat["p95"]),
        &fmt_val_1(&lat["p50"]),
        &fmt_val_1(&lat["p99"]),
        &fmt_val_1(&lat["max"]),
        lang,
    );

    Some(LatencyBreakdownView {
        heading: i18n::rpt("lat_where_heading", lang),
        bar_title,
        bar_subtitle,
        segments,
        conn_lbl: i18n::rpt("lat_conn_lbl", lang),
        conn_ms: fmt_val_1(&shares["connect_tls_p95_ms"]),
        conn_pct: pct(Some(c_w / 100.0)),
        ttfb_lbl: i18n::rpt("lat_ttfb_lbl", lang),
        ttfb_ms: fmt_1dp(ttfb_ms),
        ttfb_pct: pct(Some(t_w / 100.0)),
        recv_lbl: i18n::rpt("lat_recv_lbl", lang),
        recv_ms: fmt_val_1(&shares["receiving_p95_ms"]),
        recv_pct: pct(Some(r_w / 100.0)),
        norm_note: i18n::rpt("lat_norm_note", lang),
        server_note_text,
        server_note_warn: is_ingress_queued,
    })
}

fn build_app_subchecks(
    facts: &Value,
    app_layer_suspect: bool,
    ingress_queued: bool,
    lang: Lang,
) -> Vec<i18n::SubcheckEntry> {
    let Some(svc_diag) = facts["service"]
        .get("diagnostics")
        .filter(|v| v.is_object())
    else {
        return Vec::new();
    };
    if !svc_diag["available"].as_bool().unwrap_or(false) {
        return Vec::new();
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
    let mut items = i18n::rpt_subcheck_entries(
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
        lang,
    );
    for (field, kind, default_name) in [
        ("runtime_profiles", "runtime", "service"),
        ("gateway_engines", "gateway", "ingress"),
    ] {
        if let Some(profs) = svc_diag.get(field).and_then(|v| v.as_array()) {
            for prof in profs {
                let eng = prof.get("engine").and_then(|v| v.as_str()).unwrap_or(kind);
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
                let summary = if summary_parts.is_empty() {
                    i18n::na_label(lang).to_string()
                } else {
                    summary_parts.join(" · ")
                };
                items.push(i18n::rpt_signal_profile_entry(
                    kind,
                    default_name,
                    eng,
                    &summary,
                    degraded,
                    lang,
                ));
            }
        }
    }
    if let Some(prof) = facts.get("profile").filter(|v| v.is_object()) {
        if let Some(top_fns) = prof["top_functions"].as_array().filter(|a| !a.is_empty()) {
            let src = prof["source"].as_str().unwrap_or("profile");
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
            items.push(i18n::rpt_cpu_profile_entry(
                src,
                &top_parts.join(" · "),
                dominant,
                lang,
            ));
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
            let name = dep["name"].as_str().unwrap_or("dependency");
            let cpu_pct = pct(cpu_r);
            let thr_pct = pct(thr);
            let mem_pct = pct(mem_r);
            items.push(i18n::rpt_dep_subcheck_entry(
                &i18n::DepSubcheck {
                    name_esc: name,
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
                let eng = dbe.get("engine").and_then(|v| v.as_str()).unwrap_or("db");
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
                items.push(i18n::rpt_dep_db_engine_entry(
                    &i18n::DepDbEngineSubcheck {
                        name_esc: name,
                        engine_esc: eng,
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
                let eng = ce.get("engine").and_then(|v| v.as_str()).unwrap_or("cache");
                let hit_ratio_min = ce.get("hit_ratio_min").and_then(|v| v.as_f64());
                let evicted_per_sec = ce.get("evicted_keys_per_sec_peak").and_then(|v| v.as_f64());
                let mem_r = ce.get("memory_used_ratio_peak").and_then(|v| v.as_f64());
                let frag_ratio = ce
                    .get("mem_fragmentation_ratio_peak")
                    .and_then(|v| v.as_f64());
                let blocked_clients = ce.get("blocked_clients_peak").and_then(|v| v.as_f64());
                let cache_bad = !crate::middleware::cache_engine_symptoms(ce).is_empty();
                items.push(i18n::rpt_dep_cache_engine_entry(
                    &i18n::DepCacheEngineSubcheck {
                        name_esc: name,
                        engine_esc: eng,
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
                let eng = mq.get("engine").and_then(|v| v.as_str()).unwrap_or("mq");
                let lag_peak = mq.get("consumer_lag_peak").and_then(|v| v.as_f64());
                let lag_delta = mq.get("consumer_lag_delta").and_then(|v| v.as_f64());
                let skew_ratio = mq.get("partition_skew_ratio_peak").and_then(|v| v.as_f64());
                let unacked_peak = mq.get("unacked_messages_peak").and_then(|v| v.as_f64());
                let broker_issues_peak = mq.get("broker_issues_peak").and_then(|v| v.as_f64());
                let mq_bad = !crate::middleware::mq_engine_symptoms(mq).is_empty();
                items.push(i18n::rpt_dep_mq_engine_entry(
                    &i18n::DepMqEngineSubcheck {
                        name_esc: name,
                        engine_esc: eng,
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
                        let eng = prof.get("engine").and_then(|v| v.as_str()).unwrap_or(kind);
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
                        let summary = if summary_parts.is_empty() {
                            i18n::na_label(lang).to_string()
                        } else {
                            summary_parts.join(" · ")
                        };
                        items.push(i18n::rpt_signal_profile_entry(
                            kind, name, eng, &summary, degraded, lang,
                        ));
                    }
                }
            }
        }
    }
    items
}

fn build_l3_chain_view(facts: &Value, lang: Lang) -> Option<L3ChainView<'static>> {
    let ca = facts.get("chain_analysis").filter(|v| v.is_object())?;
    let empty_vec = Vec::new();
    let hops_arr = ca["hops"].as_array().unwrap_or(&empty_vec);
    let resil = &ca["resilience"];
    let e2e = &ca["e2e_latency_ms"];
    let late_probe = &ca["late_callback_probe"];
    let bn = ca.get("bottleneck_hop").filter(|v| v.is_object());

    let weighted_hops: Vec<&Value> = hops_arr
        .iter()
        .filter(|h| h["share_of_e2e"].as_f64().is_some_and(|s| s > 0.0))
        .collect();
    let (bar_title, bar_subtitle) = i18n::rpt_l3_bar_parts(
        &fmt_val(&e2e["p95"]),
        ca["total_traces"].as_i64().unwrap_or(0),
        ca["completed_traces"].as_i64().unwrap_or(0),
        ca["failed_traces"].as_i64().unwrap_or(0),
        lang,
    );
    let bar_segments: Vec<L3BarSegment> = weighted_hops
        .iter()
        .enumerate()
        .map(|(idx, h)| {
            let color = HOP_PALETTE[idx % HOP_PALETTE.len()];
            let w = h["share_of_e2e"].as_f64().unwrap() * 100.0;
            let service = h["service"].as_str().unwrap_or("").to_string();
            let kind = h["kind"].as_str().unwrap_or("").to_string();
            let label = if w >= 16.0 {
                format!("{service} {w:.0}%")
            } else {
                String::new()
            };
            L3BarSegment {
                width_pct: format!("{w:.2}"),
                color,
                label,
                service,
                kind,
                p95_ms: fmt_val(&h["p95_ms"]),
                share_pct: format!("{w:.1}%"),
            }
        })
        .collect();

    let hops: Vec<L3HopRow<'static>> = hops_arr
        .iter()
        .map(|h| {
            let mode = h["mode"].as_str().unwrap_or("");
            let (mode_label, mode_tone) = i18n::chain_mode_meta(mode, lang);
            let is_bottleneck =
                bn.is_some_and(|b| b["service"] == h["service"] && b["kind"] == h["kind"]);
            L3HopRow {
                service: h["service"].as_str().unwrap_or("").to_string(),
                kind: h["kind"].as_str().unwrap_or("").to_string(),
                is_bottleneck,
                mode_tone,
                mode_label: mode_label.to_string(),
                observed_hops: h["observed_hops"].as_i64().unwrap_or(0),
                p50_ms: fmt_val(&h["p50_ms"]),
                p95_ms: fmt_val(&h["p95_ms"]),
                share: pct(h["share_of_e2e"].as_f64()),
                error_count: h["error_count"].as_i64().unwrap_or(0),
            }
        })
        .collect();

    let hop_columns = vec![
        TableCol {
            label: i18n::rpt("l3_col_service", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("l3_col_stage", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("l3_col_mode", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("l3_col_hops", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("l3_col_p50", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("l3_col_p95", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("l3_col_share", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("l3_col_errors", lang).into(),
            numeric: true,
        },
    ];

    let late_probe_text = i18n::rpt_l3_late_probe_txt(
        late_probe.get("passed").and_then(|v| v.as_bool()),
        late_probe
            .get("attempted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        &late_probe["status"].to_string(),
        lang,
    );
    let resil_metrics = vec![
        LabelValueItem {
            label: i18n::rpt("l3_m_retries", lang),
            value: resil["total_retries"].as_i64().unwrap_or(0),
        },
        LabelValueItem {
            label: i18n::rpt("l3_m_dups", lang),
            value: resil["duplicate_deliveries"].as_i64().unwrap_or(0),
        },
        LabelValueItem {
            label: i18n::rpt("l3_m_restarts", lang),
            value: resil["consumer_restarts"].as_i64().unwrap_or(0),
        },
        LabelValueItem {
            label: i18n::rpt("l3_m_late_rej", lang),
            value: resil["late_callbacks_rejected"].as_i64().unwrap_or(0),
        },
        LabelValueItem {
            label: i18n::rpt("l3_m_marker_rej", lang),
            value: resil["marker_missing_rejected"].as_i64().unwrap_or(0),
        },
    ];

    let mut disclosures = Vec::new();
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
        disclosures.push(i18n::rpt_l3_mock_disclosure(&mock_svcs.join(", "), lang));
    }
    if let Some(diffs) = ca["environment_diffs"].as_array() {
        for d in diffs {
            if let Some(s) = d.as_str() {
                disclosures.push(s.to_string());
            }
        }
    }

    Some(L3ChainView {
        heading: i18n::rpt("l3_heading", lang),
        bar_title,
        bar_subtitle,
        bar_segments,
        hop_columns,
        empty_hops_text: i18n::rpt("l3_empty_hops_text", lang),
        bn_badge: i18n::rpt("l3_bn_badge", lang),
        hops,
        resil_heading: i18n::rpt("l3_resil_title", lang),
        late_probe_label: i18n::rpt("l3_late_probe_lbl", lang),
        late_probe_text,
        resil_metrics,
        disclosure_title: i18n::rpt("l3_disclosure_title", lang),
        disclosures,
    })
}

fn build_l2_lifecycle_view(
    facts: &Value,
    lang: Lang,
) -> (Option<L2LifecycleView<'static>>, Option<ContextNoticeView>) {
    let Some(wl) = facts.get("write_lifecycle").filter(|v| v.is_object()) else {
        return (None, None);
    };
    let probe = &wl["misrouting_probe"];
    let drain = &wl["drain"];
    let cln = &wl["cleanup"];
    let res = &wl["residue_check"];
    let sub_lat = &wl["submit_latency_ms"];
    let comp_lat = &wl["completion_latency_ms"];

    let mk_pill =
        |title: &'static str, passed: Option<bool>, detail: String| -> L2StagePillView<'static> {
            let (status_label, status_tone, extra_cls) = match passed {
                Some(true) => (i18n::rpt("l2_pass", lang), "ok", ""),
                Some(false) => (i18n::rpt("l2_fail", lang), "bad", " fail"),
                None => (i18n::rpt("l2_skip", lang), "warn", " skip"),
            };
            L2StagePillView {
                title,
                extra_cls,
                status_tone,
                status_label,
                detail,
            }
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

    let mut iso_rows = Vec::new();
    let mut mock_names = Vec::new();
    if let Some(iso) = wl.get("isolation_dependencies").and_then(|v| v.as_object()) {
        let sorted: BTreeMap<&String, &Value> = iso.iter().collect();
        for (domain, mode_val) in sorted {
            let mode = mode_val.as_str().unwrap_or("");
            let (mode_label, mode_tone) = i18n::iso_mode_meta(mode, lang);
            let d_label = i18n::iso_domain_label(domain, lang);
            if mode == "mock" {
                mock_names.push(d_label);
            }
            iso_rows.push(L2IsoRowView {
                domain: d_label.to_string(),
                mode_tone,
                mode_label: mode_label.to_string(),
            });
        }
    }
    let mock_notice = if !mock_names.is_empty() {
        let (title, body) =
            i18n::rpt_l2_mock_notice_parts(&mock_names.join(i18n::list_sep(lang)), lang);
        Some(ContextNoticeView {
            tone: "warn",
            title,
            body,
        })
    } else {
        None
    };

    let fairness_warn_body = wl
        .get("async_fairness")
        .filter(|v| v.get("starvation_suspected").and_then(|b| b.as_bool()) == Some(true))
        .and_then(|v| v["summary"].as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("")
        .to_string();
    let fairness_warn_title = if fairness_warn_body.is_empty() {
        ""
    } else {
        i18n::rpt("l2_fairness_title", lang)
    };

    let view = L2LifecycleView {
        heading: i18n::rpt("l2_heading", lang),
        pills: vec![
            mk_pill(i18n::rpt("l2_s1", lang), probe_passed, probe_detail),
            mk_pill(i18n::rpt("l2_s2", lang), Some(term_ok_all), term_detail),
            mk_pill(i18n::rpt("l2_s3", lang), drained, drain_detail),
            mk_pill(i18n::rpt("l2_s4", lang), Some(cln_res_ok), cln_res_detail),
        ],
        fairness_warn_title,
        fairness_warn_body,
        iso_summary: i18n::rpt_l2_iso_details_summary(iso_rows.len(), lang),
        iso_toggle: i18n::rpt("app_toggle", lang),
        iso_columns: vec![
            TableCol {
                label: i18n::rpt("l2_iso_col_domain", lang).into(),
                numeric: false,
            },
            TableCol {
                label: i18n::rpt("l2_iso_col_mode", lang).into(),
                numeric: false,
            },
        ],
        iso_rows,
    };
    (Some(view), mock_notice)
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

fn build_error_breakdown_view(facts: &Value, lang: Lang) -> Option<ErrorBreakdownView<'static>> {
    let err_bd = facts
        .get("error_breakdown")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())?;
    let rows = err_bd
        .iter()
        .take(10)
        .map(|item| ErrorBreakdownRow {
            code: item["code"].as_str().unwrap_or("error").to_string(),
            count: item["count"].as_u64().unwrap_or(0),
            sample: item["sample"].as_str().unwrap_or("—").to_string(),
        })
        .collect();
    Some(ErrorBreakdownView {
        heading: i18n::rpt("err_bd_h_text", lang),
        columns: vec![
            TableCol {
                label: i18n::rpt("err_bd_col_code", lang).into(),
                numeric: false,
            },
            TableCol {
                label: i18n::rpt("err_bd_col_count", lang).into(),
                numeric: true,
            },
            TableCol {
                label: i18n::rpt("err_bd_col_detail", lang).into(),
                numeric: false,
            },
        ],
        rows,
    })
}

fn build_by_step_view(
    facts: &Value,
    max_p95_limit: Option<f64>,
    lang: Lang,
) -> Option<ByStepView<'static>> {
    let by_step = facts
        .get("by_step")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() >= 2)?;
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

    let rows = by_step
        .iter()
        .map(|st| {
            let p95 = st["latency_ms"]["p95"].as_f64();
            let breached = matches!((max_p95_limit, p95), (Some(lim), Some(p)) if p > lim);
            let is_slowest = matches!((slowest, fastest, p95), (Some(sl), Some(fa), Some(p)) if p95_vals.len() >= 2 && (p - sl).abs() < 1e-9 && sl > fa * 1.5);
            let biz_rate = st["business_request_success_rate"].as_f64();
            let biz_bad = biz_rate.is_some_and(|r| r < 1.0);
            let mut badges = Vec::new();
            if breached {
                badges.push(BadgeView {
                    tone: "bad",
                    label: i18n::rpt("step_breach", lang),
                });
            } else if is_slowest {
                badges.push(BadgeView {
                    tone: "warn",
                    label: i18n::rpt("step_slowest", lang),
                });
            }
            if biz_bad {
                badges.push(BadgeView {
                    tone: "bad",
                    label: i18n::rpt("step_biz_bad", lang),
                });
            }
            ByStepRow {
                name: st["name"].as_str().unwrap_or("").to_string(),
                badges,
                requests: st["requests"].as_i64().unwrap_or(0),
                share: pct(st["request_share"].as_f64()),
                biz_rate: pct(biz_rate),
                http_failed: st["http_failed"].as_i64().unwrap_or(0),
                p50_ms: fmt_val_1(&st["latency_ms"]["p50"]),
                p95_ms: fmt_1dp(p95),
                ttfb_p95_ms: fmt_val_1(&st["ttfb_ms"]["p95"]),
            }
        })
        .collect();
    let sel_note = if facts["planned"].get("selection").and_then(|v| v.as_str()) == Some("weighted")
    {
        i18n::rpt("step_sel_weighted", lang)
    } else {
        i18n::rpt("step_sel_seq", lang)
    };
    Some(ByStepView {
        heading: i18n::rpt("step_h_text", lang),
        subtitle: i18n::rpt_bystep_sub(sel_note, by_step.len(), lang),
        columns: vec![
            TableCol {
                label: i18n::rpt("step_col_name", lang).into(),
                numeric: false,
            },
            TableCol {
                label: i18n::rpt("step_col_reqs", lang).into(),
                numeric: true,
            },
            TableCol {
                label: i18n::rpt("step_col_biz", lang).into(),
                numeric: true,
            },
            TableCol {
                label: i18n::rpt("step_col_fail", lang).into(),
                numeric: true,
            },
            TableCol {
                label: i18n::rpt("l3_col_p50", lang).into(),
                numeric: true,
            },
            TableCol {
                label: i18n::rpt("l3_col_p95", lang).into(),
                numeric: true,
            },
            TableCol {
                label: i18n::rpt("step_col_ttfb", lang).into(),
                numeric: true,
            },
        ],
        rows,
    })
}

fn build_trace_breakdown_views(
    facts: &Value,
    lang: Lang,
) -> (
    Option<TraceMainView<'static>>,
    Option<TraceRefView<'static>>,
) {
    let Some(tb) = facts.get("trace_breakdown").filter(|v| v.is_object()) else {
        return (None, None);
    };
    let empty_vec = Vec::new();
    let top_spans = tb["top_spans"].as_array().unwrap_or(&empty_vec);
    let traces = tb["traces"].as_array().unwrap_or(&empty_vec);
    let slow_traces = tb["slow_traces"].as_array().unwrap_or(&empty_vec);
    if top_spans.is_empty() && slow_traces.is_empty() && traces.is_empty() {
        return (None, None);
    }

    let backend = tb["backend"].as_str().unwrap_or("");
    let backend_status = tb["backend_status"].as_str().unwrap_or("");
    let backend_error = tb["backend_error"].as_str();
    let found = tb["found_traces"].as_u64().unwrap_or(0);
    let queried = tb["queried_traces"].as_u64().unwrap_or(0);
    let total_spans = tb["total_spans"].as_u64().unwrap_or(0);

    let span_columns = vec![
        TableCol {
            label: i18n::rpt("trace_col_op", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("trace_col_kind", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("trace_col_calls", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("trace_col_p50", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("trace_col_p95", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("trace_col_total", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("trace_col_share", lang).into(),
            numeric: true,
        },
    ];
    let sample_columns = vec![
        TableCol {
            label: i18n::rpt("trace_s_col_id", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("trace_s_col_step", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("trace_s_col_http", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("trace_s_col_total", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("trace_s_col_ttfb", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("trace_s_col_spans", lang).into(),
            numeric: true,
        },
        TableCol {
            label: i18n::rpt("trace_s_col_top", lang).into(),
            numeric: false,
        },
    ];

    let sample_list = if !traces.is_empty() {
        traces
    } else {
        slow_traces
    };
    let sample_rows: Vec<TraceSampleRowView> = sample_list
        .iter()
        .take(10)
        .map(|tr| {
            let span_count = tr
                .get("span_count")
                .and_then(|v| v.as_u64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "—".into());
            let top_span = tr
                .get("top_span")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let top_span_compact = if top_span.is_empty() {
                String::new()
            } else {
                compact_top_span_label(&top_span)
            };
            let status = tr
                .get("status")
                .and_then(|v| v.as_i64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "—".into());
            let duration = match tr.get("completion_ms").and_then(|v| v.as_f64()) {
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
            TraceSampleRowView {
                trace_id: tr["trace_id"].as_str().unwrap_or("").to_string(),
                step: tr["step"].as_str().unwrap_or("").to_string(),
                status,
                duration,
                ttfb: fmt_val_1(&tr["ttfb_ms"]),
                span_count,
                top_span,
                top_span_compact,
            }
        })
        .collect();

    let is_main = !top_spans.is_empty()
        || backend_status == "unreachable"
        || (backend_status == "empty" && queried > 0);
    if !is_main {
        let shown_cnt = sample_rows.len();
        return (
            None,
            Some(TraceRefView {
                standalone_heading: i18n::rpt("trace_samples_heading", lang),
                summary: i18n::rpt_trace_uncollected_summary(shown_cnt, lang),
                toggle: i18n::rpt("trace_uncollected_toggle", lang),
                note_html: render_inline_code_html(i18n::rpt("trace_uncollected_note", lang)),
                sample_columns,
                sample_rows,
            }),
        );
    }

    let mk_span_row = |sp: &Value| -> TraceSpanRowView<'static> {
        let kind = sp["kind"].as_str().unwrap_or("internal");
        let kind_tone = match kind {
            "db" => "warn",
            "http_client" => "bad",
            "messaging" => "warn",
            _ => "",
        };
        TraceSpanRowView {
            operation: sp["operation"].as_str().unwrap_or("").to_string(),
            n_plus_one: sp["n_plus_one_suspect"].as_bool() == Some(true),
            peer: sp
                .get("peer")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            kind_tone,
            kind_label: i18n::trace_kind_label(kind, lang),
            avg_calls: fmt_val_1(&sp["avg_calls_per_trace"]),
            p50_ms: fmt_val_1(&sp["p50_ms"]),
            p95_ms: fmt_val_1(&sp["p95_ms"]),
            total_ms: fmt_val_1(&sp["total_ms_per_trace_avg"]),
            share: pct(sp["share_of_trace_avg"].as_f64()),
        }
    };

    let mut notice_danger = false;
    let mut notice_text = String::new();
    let mut bar_title = "";
    let mut bar_subtitle = String::new();
    let mut bar_segments = Vec::new();
    let mut step_groups = Vec::new();
    let mut flat_primary_rows = Vec::new();
    let mut flat_extra_summary = String::new();
    let mut flat_extra_rows = Vec::new();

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

        if !weighted.is_empty() {
            let (bt, bs) = i18n::rpt_trace_bar_parts(backend, found, queried, total_spans, lang);
            bar_title = bt;
            bar_subtitle = bs;
            for (idx, sp) in weighted.iter().enumerate() {
                let color = HOP_PALETTE[idx % HOP_PALETTE.len()];
                let raw_sh = sp["share_of_trace_avg"].as_f64().unwrap_or(0.0);
                let w = (raw_sh / norm) * 100.0;
                let op = sp["operation"].as_str().unwrap_or("");
                let short_op = compact_bar_label(op, 44);
                let short_label = if w >= 18.0 {
                    format!("{short_op} {:.0}%", raw_sh * 100.0)
                } else {
                    String::new()
                };
                bar_segments.push(TraceBarSegView {
                    width_pct: format!("{w:.2}"),
                    color,
                    operation: op.to_string(),
                    short_label,
                    compact_op: compact_operation_label(op),
                    kind_label: i18n::trace_kind_label(
                        sp["kind"].as_str().unwrap_or("internal"),
                        lang,
                    ),
                    total_ms: fmt_val_1(&sp["total_ms_per_trace_avg"]),
                    share_pct: format!("{:.1}%", raw_sh * 100.0),
                });
            }
        }

        let mut raw_step_groups: Vec<(&str, &Vec<Value>)> = tb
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
        raw_step_groups.sort_by(|a, b| {
            let ta = a.1[0]["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0);
            let tb_v = b.1[0]["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0);
            tb_v.total_cmp(&ta)
        });

        if raw_step_groups.len() >= 2 {
            let mut step_trace_counts: HashMap<&str, usize> = HashMap::new();
            for tr in traces {
                if tr["found"].as_bool() == Some(true) {
                    if let Some(st) = tr["step"].as_str() {
                        *step_trace_counts.entry(st).or_insert(0) += 1;
                    }
                }
            }
            for (step_name, spans) in &raw_step_groups {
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
                let (step_prefix, count_badge, top_summary) =
                    i18n::rpt_trace_step_parts(tr_cnt, &top_ms, &top_sh, lang);

                let mut primary_rows = Vec::new();
                let mut extra_rows = Vec::new();
                let mut extra_max_ms: f64 = 0.0;
                for (idx, sp) in spans.iter().take(15).enumerate() {
                    let sh = sp["share_of_trace_avg"].as_f64().unwrap_or(0.0);
                    let n1 = sp["n_plus_one_suspect"].as_bool().unwrap_or(false);
                    if idx < 3 || sh >= 0.02 || n1 {
                        primary_rows.push(mk_span_row(sp));
                    } else {
                        extra_rows.push(mk_span_row(sp));
                        extra_max_ms =
                            extra_max_ms.max(sp["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0));
                    }
                }
                let extra_summary = if !extra_rows.is_empty() {
                    i18n::rpt_trace_step_more_summary(
                        step_name,
                        extra_rows.len(),
                        &fmt_1dp(Some(extra_max_ms)),
                        lang,
                    )
                } else {
                    String::new()
                };
                step_groups.push(TraceStepGroupView {
                    step_prefix,
                    step_name: (*step_name).to_string(),
                    count_badge,
                    top_summary,
                    primary_rows,
                    extra_summary,
                    extra_rows,
                });
            }
        } else {
            let mut extra_max_ms: f64 = 0.0;
            for (idx, sp) in top_spans.iter().take(15).enumerate() {
                let sh = sp["share_of_trace_avg"].as_f64().unwrap_or(0.0);
                let n1 = sp["n_plus_one_suspect"].as_bool().unwrap_or(false);
                if idx < 5 || sh >= 0.02 || n1 {
                    flat_primary_rows.push(mk_span_row(sp));
                } else {
                    flat_extra_rows.push(mk_span_row(sp));
                    extra_max_ms =
                        extra_max_ms.max(sp["total_ms_per_trace_avg"].as_f64().unwrap_or(0.0));
                }
            }
            if !flat_extra_rows.is_empty() {
                flat_extra_summary = i18n::rpt_trace_more_spans_summary(
                    flat_extra_rows.len(),
                    &fmt_1dp(Some(extra_max_ms)),
                    lang,
                );
            }
        }
    } else if backend_status == "unreachable" {
        notice_danger = true;
        notice_text = i18n::rpt_trace_backend_unavailable(backend, queried, backend_error, lang);
    } else if backend_status == "empty" && queried > 0 {
        notice_text = i18n::rpt_traces_not_found(backend, queried, lang);
    }

    let samples_summary = i18n::rpt_trace_samples_summary(sample_rows.len(), lang);
    (
        Some(TraceMainView {
            heading: i18n::rpt("trace_heading", lang),
            notice_danger,
            notice_text,
            bar_title,
            bar_subtitle,
            bar_segments,
            span_columns,
            n1_badge: i18n::rpt("trace_n1_badge", lang),
            toggle_label: i18n::rpt("app_toggle", lang),
            step_groups,
            flat_primary_rows,
            flat_extra_summary,
            flat_extra_rows,
            samples_summary,
            sample_columns,
            sample_rows,
        }),
        None,
    )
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
        hero_note_title,
        hero_note_body,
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
        let (nt, nb) = if !boundaries.is_empty() {
            (
                i18n::rpt("diag_bound_scope", lang),
                boundaries.join(i18n::clause_sep(lang)),
            )
        } else {
            ("", String::new())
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
            nt,
            nb,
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

        let (nt, nb) = if verdict == "invalid_measurement"
            && has_gen_hyp
            && primary_hyp.is_some_and(|p| p["code"].as_str() != Some("GENERATOR_BOTTLENECK"))
        {
            i18n::rpt_hero_inv_explainer_parts(
                &fmt_num(p95_val),
                planned["max_concurrency"].as_i64().unwrap_or(0),
                arrival["dropped_iterations"].as_i64().unwrap_or(0),
                lang,
            )
        } else {
            ("", String::new())
        };
        (
            tone, kicker, title, desc, ch_val, ch_tone, ch_desc, next, nt, nb,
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
        note_title: hero_note_title,
        note_body: hero_note_body,
    };

    let latency_breakdown = build_latency_breakdown(facts, lang);
    let error_breakdown = build_error_breakdown_view(facts, lang);
    let runtime_params = build_runtime_params(facts);
    let tuning_cards = build_tuning_cards(diagnosis, lang);
    let l3_chain = build_l3_chain_view(facts, lang);
    let (l2_lifecycle, l2_mock_notice) = build_l2_lifecycle_view(facts, lang);
    let mut context_notices: Vec<ContextNoticeView> = Vec::new();
    if let Some(n) = l2_mock_notice {
        context_notices.push(n);
    }
    if let Some(wu) = facts.get("warmup").filter(|v| v.is_object()) {
        let converged = wu["converged"].as_bool().unwrap_or(false);
        let actual_s = wu["actual_seconds"].as_f64().unwrap_or(0.0);
        let reqs = wu["warmup_requests"].as_u64().unwrap_or(0);
        let (tone, title, body) = i18n::rpt_warmup_notice_parts(converged, actual_s, reqs, lang);
        context_notices.push(ContextNoticeView { tone, title, body });
    } else if let Some(cs) = facts.get("cold_start_hint").filter(|v| v.is_object()) {
        if cs["detected"].as_bool() == Some(true) {
            let open_ms = cs["opening_p95_ms"].as_f64().unwrap_or(0.0);
            let steady_ms = cs["steady_p95_ms"].as_f64().unwrap_or(0.0);
            let ratio = cs["ratio"].as_f64().unwrap_or(0.0);
            let (title, body) = i18n::rpt_cold_start_notice_parts(open_ms, steady_ms, ratio, lang);
            context_notices.push(ContextNoticeView {
                tone: "warn",
                title,
                body,
            });
        }
    }
    let by_step = build_by_step_view(facts, max_p95_limit, lang);
    let (trace_main, trace_ref) = build_trace_breakdown_views(facts, lang);

    let layer_audit = if !layers.is_empty() {
        let mut cleared_cards = Vec::new();
        let mut focus_cards = Vec::new();
        let mut suspect_cnt = 0;
        for (idx, item) in layers.iter().enumerate() {
            let st_key = item["status"].as_str().unwrap_or("");
            let l_key = item["layer"].as_str().unwrap_or("");
            let l_label = i18n::layer_label(l_key, lang);
            let (st_text, st_tone) = i18n::layer_status_meta(st_key, lang);
            let subchecks = if l_key == "app_runtime_and_dependencies" {
                let ingress_q = facts["timing_shares"]["ingress_queued"]
                    .as_bool()
                    .unwrap_or(false);
                build_app_subchecks(facts, st_key == "suspect", ingress_q, lang)
            } else {
                Vec::new()
            };
            let card = LayerCardView {
                status_key: st_key.to_string(),
                wide: !subchecks.is_empty(),
                tag: i18n::rpt_layer_tag(idx + 1, lang),
                label: l_label,
                status_tone: st_tone,
                status_label: st_text,
                summary: item["summary"].as_str().unwrap_or("").to_string(),
                evidence: item["evidence"].as_str().unwrap_or("").to_string(),
                subchecks,
            };
            if st_key == "cleared" {
                cleared_cards.push(card);
            } else {
                if st_key == "suspect" {
                    suspect_cnt += 1;
                }
                focus_cards.push(card);
            }
        }
        let cleared_cnt = cleared_cards.len();
        let (heading, subtitle) = i18n::rpt_layers_heading_parts(cleared_cnt, suspect_cnt, lang);
        Some(LayerAuditView {
            heading,
            subtitle,
            cleared_prefix: i18n::rpt_layers_cleared_prefix(cleared_cnt, layers.len(), lang),
            cleared_toggle: i18n::rpt("layers_cleared_toggle", lang),
            cleared_cards,
            focus_cards,
        })
    } else {
        None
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

    let planned_rps_s = fmt_val_1(&planned["requests_per_second"]);
    let steady_rps_s = fmt_val_1(&arrival["steady_rps"]);
    let arr_pct_s = pct(arrival["arrival_ratio"].as_f64());
    let dropped_n = arrival["dropped_iterations"].as_i64().unwrap_or(0);
    let peak_vus_s = fmt_val(&arrival["peak_vus"]);
    let max_conc_n = planned["max_concurrency"].as_i64().unwrap_or(0);
    let biz_req_pct_s = pct(biz["request_success_rate"].as_f64());
    let biz_iter_pct_s = pct(biz["iteration_success_rate"].as_f64());
    let http_ok_pct_s = pct(http["success_rate"].as_f64());
    let http_fail_n = http["failed_requests"].as_i64().unwrap_or(0);
    let p50_s = fmt_val_1(&lat["p50"]);
    let p99_s = fmt_val_1(&lat["p99"]);
    let max_lat_s = fmt_val_1(&lat["max"]);
    let lat_obs_n = lat["observed"].as_i64().unwrap_or(0);

    let kpi_cards = vec![
        DiagKpiCardView {
            title: i18n::rpt("kpi_t_arrival", lang),
            subtitle: i18n::rpt_kpi_plan(&planned_rps_s, lang),
            value: steady_rps_s,
            unit: "req/s",
            value_class: "",
            sub_left: i18n::rpt_kpi_ratio(&arr_pct_s, lang),
            sub_right: i18n::rpt_kpi_drop_vu(dropped_n, &peak_vus_s, max_conc_n, lang),
        },
        DiagKpiCardView {
            title: i18n::rpt("kpi_t_biz", lang),
            subtitle: String::new(),
            value: biz_req_pct_s,
            unit: i18n::rpt("kpi_u_biz", lang),
            value_class: "",
            sub_left: i18n::rpt_kpi_iter(&biz_iter_pct_s, lang),
            sub_right: i18n::rpt_kpi_http_fail(&http_ok_pct_s, http_fail_n, lang),
        },
        DiagKpiCardView {
            title: i18n::rpt("kpi_t_lat", lang),
            subtitle: p95_cap,
            value: fmt_1dp(p95_val),
            unit: "ms P95",
            value_class: p95_cls,
            sub_left: format!("P50 {p50_s} · P99 {p99_s}"),
            sub_right: i18n::rpt_kpi_max_samples(&max_lat_s, lat_obs_n, lang),
        },
        DiagKpiCardView {
            title: i18n::rpt("kpi_t_res", lang),
            subtitle: format!("/ {cpu_pct_txt}"),
            value: fmt_val(&svc_cpu["peak"]),
            unit: i18n::rpt("kpi_u_cpu", lang),
            value_class: "",
            sub_left: mem_pct_txt,
            sub_right: i18n::rpt_kpi_deps_rec(deps_label, rec_label, lang),
        },
    ];

    let trend_charts = metrics
        .and_then(|m| m.get("buckets"))
        .and_then(|v| v.as_array())
        .filter(|buckets| buckets.len() >= 2)
        .map(|buckets| {
            let req_series: Vec<Option<f64>> = buckets
                .iter()
                .map(|b| Some(b["requests"].as_f64().unwrap_or(0.0)))
                .collect();
            let lat_series: Vec<Option<f64>> = buckets
                .iter()
                .map(|b| b["latency_ms"]["p95"].as_f64())
                .collect();
            TrendChartsView {
                heading: i18n::rpt("charts_heading", lang),
                cards: vec![
                    TrendChartCard {
                        title: i18n::rpt("charts_rps", lang),
                        unit: "/ req/s",
                        svg: chart_svg(&req_series),
                        note: i18n::rpt_buckets_note(buckets.len(), lang),
                    },
                    TrendChartCard {
                        title: i18n::rpt("charts_p95", lang),
                        unit: "/ ms",
                        svg: chart_svg(&lat_series),
                        note: i18n::rpt("charts_p95_note", lang).into(),
                    },
                ],
            }
        });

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
        i18n::rpt_gaps_list_text(&gap_strs.join(i18n::list_sep(lang)), lang)
    } else {
        i18n::rpt("app_gaps_none_text", lang).into()
    };
    let app_ce_columns = vec![
        TableCol {
            label: i18n::rpt("app_ce_col_code", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("app_ce_col_sev", lang).into(),
            numeric: false,
        },
        TableCol {
            label: i18n::rpt("app_ce_col_desc", lang).into(),
            numeric: false,
        },
    ];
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
        context_notices,
        hero,
        kpi_cards,
        l2_lifecycle,
        l3_chain,
        layer_audit,
        latency_breakdown,
        error_breakdown,
        by_step,
        trace_main,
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
        trend_charts,
        trace_ref,
        appendix_open,
        appendix_summary: i18n::rpt_appendix_summary(ces.len(), gaps.len(), hyps.len(), lang),
        appendix_toggle: i18n::rpt("app_toggle", lang),
        app_ce_h: i18n::rpt("app_ce_h", lang),
        app_ce_columns,
        app_ce_empty: i18n::rpt("app_ce_empty_text", lang),
        counterexamples,
        gaps_note,
        app_hyp_h: i18n::rpt("app_hyp_h", lang),
        app_hyp_empty: i18n::rpt("app_hyp_empty_text", lang),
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
    let (subline_top, subline_runs) = i18n::rpt_cmp_subline_parts(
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
        subline_top,
        subline_runs,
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

#[derive(Debug, Clone, Default)]
pub struct SuiteReportOptions {
    pub title: Option<String>,
    pub prod_replicas: Option<u32>,
    pub user_rpm: Option<f64>,
}

pub struct SuiteScenarioInput<'a> {
    pub label: Option<String>,
    pub diagnosis: &'a Value,
}

struct SuiteRowView<'a> {
    label: String,
    sub_label: String,
    level: String,
    load_main: String,
    load_sub: String,
    load_tone: &'a str,
    success_main: String,
    success_sub: String,
    success_tone: &'a str,
    latency_main: String,
    latency_sub: String,
    latency_tone: &'a str,
    cpu_peak: String,
    cpu_tone: &'a str,
    mem_peak: String,
    mem_tone: &'a str,
    verdict_tone: &'a str,
    verdict_label: &'a str,
}

struct SuiteDetailView<'a> {
    label: String,
    level: String,
    verdict_tone: &'a str,
    verdict_code: String,
    meta_line: String,
    steps_line: String,
    bottlenecks_line: String,
    tuning_line: String,
}

#[derive(Template)]
#[template(path = "suite.html")]
struct SuiteReportTemplate<'a> {
    html_lang: &'a str,
    title: String,
    brand: &'a str,
    header_tag: &'a str,
    status_tone: &'a str,
    status_label: &'a str,
    heading: String,
    subline: String,
    part1_title: &'a str,
    hero_tone: &'a str,
    hero_kicker: &'a str,
    hero_title: String,
    hero_desc: String,
    card1_label: &'a str,
    card1_tone: &'a str,
    card1_value: String,
    card1_detail: String,
    card2_label: &'a str,
    card2_tone: &'a str,
    card2_value: String,
    card2_detail: String,
    card3_label: &'a str,
    card3_tone: &'a str,
    card3_value: &'a str,
    card3_detail: String,
    hero_note: String,
    part2_title: &'a str,
    columns: Vec<TableCol>,
    rows: Vec<SuiteRowView<'a>>,
    part3_title: &'a str,
    disclosures: Vec<String>,
    details_summary: String,
    details_toggle: &'a str,
    detail_steps_lbl: &'a str,
    detail_bn_lbl: &'a str,
    detail_tuning_lbl: &'a str,
    details: Vec<SuiteDetailView<'a>>,
    footer_note: &'a str,
    footer_meta: String,
}

struct ParsedSuiteScenario {
    label: String,
    sub_label: String,
    service: String,
    environment: String,
    scenario: String,
    run_id: String,
    level: String,
    verdict: String,
    steady_rps: Option<f64>,
    planned_rps: Option<f64>,
    arrival_ratio: Option<f64>,
    actual_reqs: i64,
    failed_reqs: i64,
    dropped_iters: i64,
    biz_ok_rate: Option<f64>,
    p95_ms: Option<f64>,
    max_p95_ms: Option<f64>,
    min_biz_ok_rate: f64,
    min_arrival_ratio: f64,
    max_cpu_ratio: f64,
    max_mem_ratio: f64,
    e2e_p95_ms: Option<f64>,
    term_ok: Option<i64>,
    term_acc: Option<i64>,
    cpu_peak: Option<f64>,
    cpu_ratio: Option<f64>,
    cpu_limit: Option<f64>,
    mem_peak: Option<f64>,
    mem_ratio: Option<f64>,
    mem_limit: Option<f64>,
    restarts: i64,
    oom: bool,
    has_mock: bool,
    zero_residue_ok: bool,
    steps_summary: Vec<String>,
    hypotheses: Vec<String>,
    tuning: Vec<String>,
}

fn parse_suite_scenario(input: &SuiteScenarioInput<'_>) -> ParsedSuiteScenario {
    let d = input.diagnosis;
    let target = &d["target"];
    let facts = &d["facts"];
    let service = target["service"].as_str().unwrap_or("unknown").to_string();
    let environment = target["environment"]
        .as_str()
        .unwrap_or("unknown")
        .to_string();
    let scenario = d["scenario"].as_str().unwrap_or("unknown").to_string();
    let run_id = d["run"].as_str().unwrap_or("").to_string();
    let level = facts["planned"]["level"]
        .as_str()
        .or_else(|| d["level"].as_str())
        .filter(|s| matches!(*s, "L1" | "L2" | "L3"))
        .unwrap_or("L1")
        .to_string();
    let verdict = d["verdict"].as_str().unwrap_or("inconclusive").to_string();
    let label = input
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| scenario.clone());
    let sub_label = if label != scenario {
        scenario.clone()
    } else {
        String::new()
    };
    let steady_rps = facts["arrival"]["steady_rps"]
        .as_f64()
        .or_else(|| facts["planned"]["requests_per_second"].as_f64());
    let planned_rps = facts["planned"]["requests_per_second"].as_f64();
    let arrival_ratio = facts["arrival"]["arrival_ratio"].as_f64();
    let actual_reqs = facts["arrival"]["actual_requests"]
        .as_i64()
        .or_else(|| facts["http"]["observed_requests"].as_i64())
        .unwrap_or(0);
    let failed_reqs = facts["business"]["failed_requests"]
        .as_i64()
        .or_else(|| facts["http"]["failed_requests"].as_i64())
        .unwrap_or(0);
    let dropped_iters = facts["arrival"]["dropped_iterations"].as_i64().unwrap_or(0);
    let biz_ok_rate = facts["business"]["request_success_rate"]
        .as_f64()
        .or_else(|| facts["http"]["success_rate"].as_f64());
    let p95_ms = facts["latency_ms"]["p95"].as_f64();
    let criteria = &d["criteria"];
    let max_p95_ms = criteria["max_p95_latency_ms"].as_f64();
    let min_biz_ok_rate = criteria["min_business_success_rate"]
        .as_f64()
        .unwrap_or(1.0);
    let min_arrival_ratio = criteria["min_arrival_ratio"].as_f64().unwrap_or(0.95);
    let max_cpu_ratio = criteria["max_service_cpu_limit_ratio"]
        .as_f64()
        .unwrap_or(0.85);
    let max_mem_ratio = criteria["max_service_memory_limit_ratio"]
        .as_f64()
        .unwrap_or(0.85);
    let write_lc = &facts["write_lifecycle"];
    let e2e_p95_ms = write_lc["completion_latency_ms"]["p95"].as_f64();
    let term_ok = write_lc["terminal_ok"].as_i64();
    let term_acc = write_lc["submit_ok"].as_i64();
    let svc_m = &facts["service"]["metrics"];
    let cpu_peak = svc_m["cpu"]["peak"].as_f64();
    let cpu_ratio = svc_m["cpu"]["peak_ratio_of_limit"].as_f64();
    let cpu_limit = svc_m["cpu"]["total_limit"].as_f64();
    let mem_peak = svc_m["memory"]["peak"].as_f64();
    let mem_ratio = svc_m["memory"]["peak_ratio_of_limit"].as_f64();
    let mem_limit = svc_m["memory"]["total_limit"].as_f64();
    let restarts = facts["service"]["diagnostics"]["restarts_delta"]
        .as_f64()
        .map(|v| v.round() as i64)
        .unwrap_or(0);
    let oom = facts["service"]["oom_detected"].as_bool().unwrap_or(false);
    let has_mock = d["counterexamples"]
        .as_array()
        .map(|arr| {
            arr.iter().any(|ce| {
                matches!(
                    ce["code"].as_str(),
                    Some("DEPENDENCY_MOCKED" | "ISOLATED_MOCK_DEPENDENCY")
                )
            })
        })
        .unwrap_or(false);
    let zero_residue_ok = write_lc["residue_check"]["passed"]
        .as_bool()
        .unwrap_or(false)
        && write_lc["residue_check"]["remaining"]
            .as_i64()
            .unwrap_or(-1)
            == 0;
    let steps_summary = facts["by_step"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let name = s["name"].as_str()?;
                    let p95 = s["latency_ms"]["p95"].as_f64()?;
                    Some(format!("{name} {p95:.1}ms"))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let hypotheses = d["hypotheses"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|h| h["code"].as_str().map(ToOwned::to_owned))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let tuning = d["tuning_recommendations"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|t| {
                    let cat = t["category"].as_str()?;
                    let dir = t["direction"].as_str().unwrap_or("optimize");
                    Some(format!("{cat} ({dir})"))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    ParsedSuiteScenario {
        label,
        sub_label,
        service,
        environment,
        scenario,
        run_id,
        level,
        verdict,
        steady_rps,
        planned_rps,
        arrival_ratio,
        actual_reqs,
        failed_reqs,
        dropped_iters,
        biz_ok_rate,
        p95_ms,
        max_p95_ms,
        min_biz_ok_rate,
        min_arrival_ratio,
        max_cpu_ratio,
        max_mem_ratio,
        e2e_p95_ms,
        term_ok,
        term_acc,
        cpu_peak,
        cpu_ratio,
        cpu_limit,
        mem_peak,
        mem_ratio,
        mem_limit,
        restarts,
        oom,
        has_mock,
        zero_residue_ok,
        steps_summary,
        hypotheses,
        tuning,
    }
}

struct SuiteAggregates {
    status_key: &'static str,
    scale_key: &'static str,
    verified_count: usize,
    total_requests: i64,
    total_failed: i64,
    overall_ok_rate: Option<f64>,
    total_restarts: i64,
    any_oom: bool,
    mocked_count: usize,
    zero_residue_count: usize,
    unique_service: Option<String>,
    unique_env: Option<String>,
    quota: Option<(f64, f64)>,
    max_cpu_peak: Option<f64>,
    max_cpu_ratio: Option<f64>,
    max_mem_peak: Option<f64>,
    max_mem_ratio: Option<f64>,
    max_verified_read_rps: Option<f64>,
    max_verified_write_rps: Option<f64>,
}

fn aggregate_suite(items: &[ParsedSuiteScenario]) -> SuiteAggregates {
    let mut services = BTreeSet::new();
    let mut envs = BTreeSet::new();
    let mut verified_count = 0usize;
    let mut any_breach = false;
    let mut total_requests = 0i64;
    let mut total_failed = 0i64;
    let mut total_restarts = 0i64;
    let mut any_oom = false;
    let mut mocked_count = 0usize;
    let mut zero_residue_count = 0usize;
    let mut quota: Option<(f64, f64)> = None;
    let mut max_cpu_peak: Option<f64> = None;
    let mut max_cpu_ratio: Option<f64> = None;
    let mut max_mem_peak: Option<f64> = None;
    let mut max_mem_ratio: Option<f64> = None;
    let mut max_verified_read_rps: Option<f64> = None;
    let mut max_verified_write_rps: Option<f64> = None;

    for it in items {
        services.insert(it.service.clone());
        envs.insert(it.environment.clone());
        if it.verdict == "verified_lower_bound" {
            verified_count += 1;
            if let Some(rps) = it.steady_rps {
                if it.level == "L1" {
                    max_verified_read_rps =
                        Some(max_verified_read_rps.map_or(rps, |cur| cur.max(rps)));
                } else {
                    max_verified_write_rps =
                        Some(max_verified_write_rps.map_or(rps, |cur| cur.max(rps)));
                }
            }
        }
        if matches!(
            it.verdict.as_str(),
            "threshold_breached" | "breached_criteria"
        ) {
            any_breach = true;
        }
        total_requests += it.actual_reqs;
        total_failed += it.failed_reqs;
        total_restarts += it.restarts;
        any_oom |= it.oom;
        if it.has_mock {
            mocked_count += 1;
        }
        if it.zero_residue_ok {
            zero_residue_count += 1;
        }
        if quota.is_none() {
            if let (Some(cl), Some(ml)) = (it.cpu_limit, it.mem_limit) {
                quota = Some((cl, ml));
            }
        }
        if let Some(c) = it.cpu_peak {
            max_cpu_peak = Some(max_cpu_peak.map_or(c, |cur| cur.max(c)));
        }
        if let Some(cr) = it.cpu_ratio {
            max_cpu_ratio = Some(max_cpu_ratio.map_or(cr, |cur| cur.max(cr)));
        }
        if let Some(m) = it.mem_peak {
            max_mem_peak = Some(max_mem_peak.map_or(m, |cur| cur.max(m)));
        }
        if let Some(mr) = it.mem_ratio {
            max_mem_ratio = Some(max_mem_ratio.map_or(mr, |cur| cur.max(mr)));
        }
    }

    let overall_ok_rate = if total_requests > 0 {
        Some(((total_requests - total_failed).max(0) as f64) / (total_requests as f64))
    } else {
        None
    };
    let status_key = if any_breach || total_failed > 0 || any_oom {
        "bottlenecks"
    } else if !items.is_empty() && verified_count == items.len() {
        "all_verified"
    } else if verified_count > 0 {
        "core_verified"
    } else {
        "review"
    };
    let scale_key = if status_key == "bottlenecks" {
        "fix"
    } else if max_cpu_ratio.is_some_and(|r| r >= 0.80) || max_mem_ratio.is_some_and(|r| r >= 0.80) {
        "watch"
    } else {
        "no_need"
    };

    SuiteAggregates {
        status_key,
        scale_key,
        verified_count,
        total_requests,
        total_failed,
        overall_ok_rate,
        total_restarts,
        any_oom,
        mocked_count,
        zero_residue_count,
        unique_service: (services.len() == 1)
            .then(|| services.into_iter().next().unwrap_or_default()),
        unique_env: (envs.len() == 1).then(|| envs.into_iter().next().unwrap_or_default()),
        quota,
        max_cpu_peak,
        max_cpu_ratio,
        max_mem_peak,
        max_mem_ratio,
        max_verified_read_rps,
        max_verified_write_rps,
    }
}

pub fn build_suite_summary(
    scenarios: &[SuiteScenarioInput<'_>],
    options: &SuiteReportOptions,
) -> Value {
    let parsed: Vec<ParsedSuiteScenario> = scenarios.iter().map(parse_suite_scenario).collect();
    let agg = aggregate_suite(&parsed);
    let rows: Vec<Value> = parsed
        .iter()
        .map(|it| {
            serde_json::json!({
                "label": it.label,
                "service": it.service,
                "environment": it.environment,
                "scenario": it.scenario,
                "level": it.level,
                "verdict": it.verdict,
                "run": it.run_id,
                "steady_rps": it.steady_rps,
                "actual_requests": it.actual_reqs,
                "failed_requests": it.failed_reqs,
                "business_success_rate": it.biz_ok_rate,
                "p95_ms": it.p95_ms,
                "e2e_p95_ms": it.e2e_p95_ms,
                "cpu_peak_cores": it.cpu_peak,
                "cpu_limit_ratio": it.cpu_ratio,
                "memory_peak_mib": it.mem_peak,
                "memory_limit_ratio": it.mem_ratio,
                "restarts_delta": it.restarts,
                "oom_detected": it.oom,
                "has_mock": it.has_mock,
                "zero_residue_verified": it.zero_residue_ok,
            })
        })
        .collect();
    serde_json::json!({
        "schema": 1,
        "kind": "suite_summary",
        "title": options.title,
        "status": agg.status_key,
        "scaling_advice": agg.scale_key,
        "service": agg.unique_service,
        "environment": agg.unique_env,
        "scenario_count": parsed.len(),
        "verified_count": agg.verified_count,
        "total_requests": agg.total_requests,
        "failed_requests": agg.total_failed,
        "overall_success_rate": agg.overall_ok_rate,
        "total_restarts": agg.total_restarts,
        "oom_detected": agg.any_oom,
        "max_cpu_peak_cores": agg.max_cpu_peak,
        "max_cpu_limit_ratio": agg.max_cpu_ratio,
        "max_memory_peak_mib": agg.max_mem_peak,
        "max_memory_limit_ratio": agg.max_mem_ratio,
        "max_verified_read_rps": agg.max_verified_read_rps,
        "max_verified_write_rps": agg.max_verified_write_rps,
        "prod_replicas": options.prod_replicas,
        "user_rpm": options.user_rpm,
        "mocked_scenarios": agg.mocked_count,
        "zero_residue_scenarios": agg.zero_residue_count,
        "scenarios": rows,
    })
}

pub fn render_suite(scenarios: &[SuiteScenarioInput<'_>], options: &SuiteReportOptions) -> String {
    render_suite_lang(scenarios, options, Lang::En)
}

pub fn render_suite_lang(
    scenarios: &[SuiteScenarioInput<'_>],
    options: &SuiteReportOptions,
    lang: Lang,
) -> String {
    let parsed: Vec<ParsedSuiteScenario> = scenarios.iter().map(parse_suite_scenario).collect();
    let agg = aggregate_suite(&parsed);
    let multi_service = agg.unique_service.is_none();
    let heading = options
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| i18n::suite_default_heading(agg.unique_service.as_deref(), lang));
    let env_display = agg
        .unique_env
        .as_deref()
        .unwrap_or_else(|| i18n::suite_rpt("multi_env", lang));
    let subline = i18n::suite_subline(env_display, parsed.len(), agg.quota, lang);

    let (status_tone, status_label, hero_tone) = match agg.status_key {
        "all_verified" => ("ok", i18n::suite_rpt("status_all_ok", lang), "ok"),
        "core_verified" => ("ok", i18n::suite_rpt("status_core_ok", lang), "ok"),
        "bottlenecks" => ("bad", i18n::suite_rpt("status_bad", lang), "bad"),
        _ => ("warn", i18n::suite_rpt("status_review", lang), "warn"),
    };
    let ok_pct = pct(agg.overall_ok_rate);
    let cpu_summary = i18n::suite_cpu_cell(agg.max_cpu_peak, agg.max_cpu_ratio, lang);
    let mem_summary = i18n::suite_mem_cell(agg.max_mem_peak, agg.max_mem_ratio);
    let hero_title = i18n::suite_hero_title(agg.status_key, agg.verified_count, parsed.len(), lang);
    let hero_lead = i18n::suite_hero_lead(agg.status_key, agg.verified_count, parsed.len(), lang);
    let hero_desc = i18n::suite_hero_desc(
        &hero_lead,
        agg.total_requests,
        &ok_pct,
        agg.total_restarts,
        &cpu_summary,
        &mem_summary,
        lang,
    );
    let card1_tone = if agg.verified_count > 0 { "ok" } else { "warn" };
    let card1_value =
        i18n::suite_capacity_value(agg.max_verified_read_rps, agg.max_verified_write_rps, lang);
    let headline_rps = agg.max_verified_read_rps.or(agg.max_verified_write_rps);
    let card1_detail =
        i18n::suite_capacity_detail(headline_rps, options.prod_replicas, options.user_rpm, lang);

    let card2_tone = if agg.any_oom {
        "bad"
    } else if agg.scale_key == "watch" {
        "warn"
    } else {
        "ok"
    };
    let card2_value = i18n::suite_resource_value(&cpu_summary, &mem_summary, lang);
    let card2_detail = i18n::suite_resource_detail(agg.total_restarts, agg.any_oom, lang);

    let (card3_tone, card3_value) = match agg.scale_key {
        "no_need" => ("ok", i18n::suite_rpt("scale_no_need", lang)),
        "watch" => ("warn", i18n::suite_rpt("scale_watch", lang)),
        _ => ("bad", i18n::suite_rpt("scale_fix", lang)),
    };
    let card3_detail = i18n::suite_stability_detail(&ok_pct, agg.total_failed, agg.scale_key, lang);
    let hero_note = if agg.mocked_count > 0 {
        i18n::suite_hero_mock_note(lang).to_string()
    } else {
        String::new()
    };

    let columns = vec![
        TableCol {
            label: i18n::suite_rpt("col_scenario", lang).to_string(),
            numeric: false,
        },
        TableCol {
            label: i18n::suite_rpt("col_load", lang).to_string(),
            numeric: true,
        },
        TableCol {
            label: i18n::suite_rpt("col_success", lang).to_string(),
            numeric: true,
        },
        TableCol {
            label: i18n::suite_rpt("col_latency", lang).to_string(),
            numeric: true,
        },
        TableCol {
            label: i18n::suite_rpt("col_cpu", lang).to_string(),
            numeric: true,
        },
        TableCol {
            label: i18n::suite_rpt("col_mem", lang).to_string(),
            numeric: true,
        },
        TableCol {
            label: i18n::suite_rpt("col_verdict", lang).to_string(),
            numeric: false,
        },
    ];

    let rows: Vec<SuiteRowView<'_>> = parsed
        .iter()
        .map(|it| {
            let (vt, vl) = match it.verdict.as_str() {
                "verified_lower_bound" => ("ok", i18n::suite_rpt("v_ok", lang)),
                "threshold_breached" | "breached_criteria" => {
                    ("bad", i18n::suite_rpt("v_breach", lang))
                }
                "invalid_measurement" => ("warn", i18n::suite_rpt("v_capped", lang)),
                _ => ("warn", i18n::suite_rpt("v_inconclusive", lang)),
            };
            let load_tone = if it.dropped_iters > 0
                || it.arrival_ratio.is_some_and(|r| r < it.min_arrival_ratio)
            {
                "warn"
            } else {
                ""
            };
            let success_tone = if it.failed_reqs > 0
                || it
                    .biz_ok_rate
                    .is_some_and(|r| r + 1e-9 < it.min_biz_ok_rate)
                || matches!((it.term_ok, it.term_acc), (Some(ok), Some(acc)) if acc > 0 && ok < acc)
            {
                "bad"
            } else {
                ""
            };
            let latency_tone = match (it.p95_ms, it.max_p95_ms) {
                (Some(p95), Some(limit)) if limit > 0.0 && p95 > limit => "bad",
                (Some(p95), Some(limit)) if limit > 0.0 && p95 >= limit * 0.80 => "warn",
                _ => "",
            };
            let cpu_tone = match it.cpu_ratio {
                Some(r) if r > it.max_cpu_ratio => "bad",
                Some(r) if r >= it.max_cpu_ratio * 0.85 => "warn",
                _ => "",
            };
            let mem_tone = if it.oom || it.mem_ratio.is_some_and(|r| r > it.max_mem_ratio) {
                "bad"
            } else if it.mem_ratio.is_some_and(|r| r >= it.max_mem_ratio * 0.85) {
                "warn"
            } else {
                ""
            };
            let sub_label = if multi_service {
                if it.sub_label.is_empty() {
                    it.service.clone()
                } else {
                    format!("{} · {}", it.service, it.sub_label)
                }
            } else {
                it.sub_label.clone()
            };
            let load_main = it
                .steady_rps
                .map(|r| format!("{r:.1} req/s"))
                .unwrap_or_else(|| "—".to_string());
            let load_sub = if it.actual_reqs > 0 {
                i18n::suite_row_load_sub(it.actual_reqs, lang)
            } else {
                String::new()
            };
            let success_main = pct(it.biz_ok_rate);
            let success_sub = match (it.term_ok, it.term_acc) {
                (Some(ok), Some(acc)) if acc > 0 => i18n::suite_row_terminal_sub(ok, acc, lang),
                _ => String::new(),
            };
            let latency_main = it
                .p95_ms
                .map(|ms| format!("{ms:.1} ms"))
                .unwrap_or_else(|| "—".to_string());
            let latency_sub = it
                .e2e_p95_ms
                .map(|ms| i18n::suite_row_e2e_sub(ms, lang))
                .unwrap_or_default();
            SuiteRowView {
                label: it.label.clone(),
                sub_label,
                level: it.level.clone(),
                load_main,
                load_sub,
                load_tone,
                success_main,
                success_sub,
                success_tone,
                latency_main,
                latency_sub,
                latency_tone,
                cpu_peak: i18n::suite_cpu_cell(it.cpu_peak, it.cpu_ratio, lang),
                cpu_tone,
                mem_peak: i18n::suite_mem_cell(it.mem_peak, it.mem_ratio),
                mem_tone,
                verdict_tone: vt,
                verdict_label: vl,
            }
        })
        .collect();

    let mut disclosures = Vec::new();
    if agg.zero_residue_count > 0 {
        disclosures.push(i18n::suite_disclosure_isolation(
            agg.zero_residue_count,
            lang,
        ));
    }
    if agg.mocked_count > 0 {
        disclosures.push(i18n::suite_disclosure_mocked(agg.mocked_count, lang));
    }
    if let Some(ext) =
        i18n::suite_disclosure_extrapolation(options.prod_replicas, options.user_rpm, lang)
    {
        disclosures.push(ext);
    }

    let details: Vec<SuiteDetailView<'_>> = parsed
        .iter()
        .map(|it| {
            let vt = match it.verdict.as_str() {
                "verified_lower_bound" => "ok",
                "threshold_breached" | "breached_criteria" => "bad",
                _ => "warn",
            };
            let planned_s = it
                .planned_rps
                .map(|r| format!("{r:.1}"))
                .unwrap_or_else(|| "—".to_string());
            let actual_s = it
                .steady_rps
                .map(|r| format!("{r:.1}"))
                .unwrap_or_else(|| "—".to_string());
            let meta_line = format!(
                "run {} · plan {planned_s} req/s · actual {actual_s} req/s · dropped {} · failed {}",
                if it.run_id.is_empty() {
                    "-"
                } else {
                    it.run_id.as_str()
                },
                it.dropped_iters,
                it.failed_reqs
            );
            SuiteDetailView {
                label: it.label.clone(),
                level: it.level.clone(),
                verdict_tone: vt,
                verdict_code: it.verdict.clone(),
                meta_line,
                steps_line: if it.steps_summary.len() >= 2 {
                    it.steps_summary.join(" · ")
                } else {
                    String::new()
                },
                bottlenecks_line: it.hypotheses.join(", "),
                tuning_line: it.tuning.join(", "),
            }
        })
        .collect();

    SuiteReportTemplate {
        html_lang: lang.html_lang(),
        title: format!("{BRAND} · {heading}"),
        brand: BRAND,
        header_tag: i18n::suite_rpt("header_tag", lang),
        status_tone,
        status_label,
        heading,
        subline,
        part1_title: i18n::suite_rpt("part1_title", lang),
        hero_tone,
        hero_kicker: i18n::suite_rpt("hero_kicker", lang),
        hero_title,
        hero_desc,
        card1_label: i18n::suite_rpt("card1_label", lang),
        card1_tone,
        card1_value,
        card1_detail,
        card2_label: i18n::suite_rpt("card2_label", lang),
        card2_tone,
        card2_value,
        card2_detail,
        card3_label: i18n::suite_rpt("card3_label", lang),
        card3_tone,
        card3_value,
        card3_detail,
        hero_note,
        part2_title: i18n::suite_rpt("part2_title", lang),
        columns,
        rows,
        part3_title: i18n::suite_rpt("part3_title", lang),
        disclosures,
        details_summary: i18n::suite_details_summary(parsed.len(), lang),
        details_toggle: i18n::suite_rpt("detail_toggle", lang),
        detail_steps_lbl: i18n::suite_rpt("detail_steps_lbl", lang),
        detail_bn_lbl: i18n::suite_rpt("detail_bn_lbl", lang),
        detail_tuning_lbl: i18n::suite_rpt("detail_tuning_lbl", lang),
        details,
        footer_note: i18n::suite_rpt("footer", lang),
        footer_meta: format!("{} scenarios · {}", parsed.len(), agg.status_key),
    }
    .render()
    .expect("Suite askama template rendering must not fail")
}
