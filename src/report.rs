//! Self-contained offline HTML reports (L0, L1.4-L3 diagnosis, L1.5 comparison).
//! Zero JavaScript, zero external fonts, zero remote assets, strict CSP.

use crate::i18n::{self, Lang};
use crate::regression::{fmt_signed_delta, DELTA_KEYS};
use chrono::{DateTime, Local, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const BRAND: &str = "LoadCompass";

const STYLE: &str = r#"
*{box-sizing:border-box}body{background:#f3f6f8;color:#142e42;margin:0;font:15px/1.6 system-ui,-apple-system,sans-serif}
main{max-width:1440px;width:96%;margin:auto;padding:28px 24px}header{border-top:4px solid #147a74;padding-top:16px}
code{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:12.5px;background:#eef4f6;color:#103247;padding:2px 6px;border-radius:5px;overflow-wrap:anywhere}
.line{display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap}
.brand{text-transform:none;font-variant:normal;color:#096961;font-weight:700}
header .brand{font-size:20px;letter-spacing:-.4px}
h1{font-size:28px;margin:10px 0 4px;overflow-wrap:anywhere}h2{font-size:18px;margin:26px 0 10px}
small,footer{color:#51687a;font-size:13px}
aside{background:#fff6dd;color:#755217;padding:12px 16px;border-left:3px solid #d2962c;margin:18px 0;border-radius:0 8px 8px 0}
aside.danger{background:#fdecea;color:#7a1f1f;border-left-color:#c93b3b}
aside.ok{background:#e7f6f2;color:#0f574f;border-left-color:#147a74}
.badge{display:inline-block;padding:2px 10px;border-radius:999px;font-size:12.5px;font-weight:600;background:#e3ebed;color:#27445a;white-space:nowrap}
.badge.ok{background:#d7f2eb;color:#0a5c53}.badge.warn{background:#fff0c7;color:#7c520f}
.badge.bad{background:#fadcd9;color:#8a1c1c}
.hero{background:#fff;border:2px solid #dce5ea;border-radius:14px;padding:20px 22px;margin:18px 0 22px;box-shadow:0 2px 10px rgba(20,46,66,.04)}
.hero.bad{border-color:#d63636;background:linear-gradient(180deg,#fff7f7 0%,#fff 55%)}
.hero.ok{border-color:#147a74;background:linear-gradient(180deg,#f1fbf8 0%,#fff 55%)}
.hero.warn{border-color:#d2962c;background:linear-gradient(180deg,#fffaf0 0%,#fff 55%)}
.hero-kicker{font-size:12.5px;font-weight:700;letter-spacing:.3px;color:#51687a;display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.hero.bad .hero-kicker{color:#a82222}.hero.ok .hero-kicker{color:#0f645c}.hero.warn .hero-kicker{color:#8c5d11}
.hero-title{font-size:24px;font-weight:750;line-height:1.3;margin:8px 0 6px;color:#102636}
.hero.bad .hero-title{color:#8a1818}.hero.ok .hero-title{color:#0b564e}
.hero-desc{margin:0 0 14px;color:#2c485e;font-size:14.5px}
.hero-note{margin:10px 0 0;padding:10px 12px;border-radius:8px;background:#fff4d6;color:#744d0e;font-size:13.5px}
.tri-grid{display:grid;grid-template-columns:repeat(3,1fr);gap:12px;margin-top:14px;padding-top:14px;border-top:1px solid #e6edf1}
.tri-item{background:#f7fafb;border:1px solid #e3ecef;border-radius:10px;padding:12px 14px}
.tri-item strong{display:block;font-size:12.5px;color:#526b7e;margin-bottom:4px}
.tri-item .tri-val{font-size:15px;font-weight:700;color:#142e42;margin-bottom:3px}
.tri-item .tri-val.bad{color:#a82222}.tri-item .tri-val.ok{color:#0e675e}.tri-item .tri-val.warn{color:#8c5d11}
.tri-item span{display:block;font-size:13px;color:#4a6375;line-height:1.45}
.bar-card{background:#fff;border:1px solid #dce5ea;border-radius:12px;padding:16px 18px;margin-bottom:14px}
.bar-track{display:flex;height:26px;border-radius:8px;overflow:hidden;background:#eaf0f3;margin:10px 0}
.bar-seg{display:flex;align-items:center;justify-content:center;color:#fff;font-size:12px;font-weight:700;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;padding:0 8px;min-width:0}
.bar-seg.conn{background:#3b7dd8}.bar-seg.ttfb{background:#d63c3c}.bar-seg.recv{background:#189b8d}
.bar-legend{display:flex;flex-wrap:wrap;gap:12px 22px;font-size:13.5px;color:#2e485c;margin-top:8px}
.bar-legend span{overflow-wrap:anywhere}
.dot{display:inline-block;width:10px;height:10px;border-radius:3px;margin-right:6px;vertical-align:middle}
.dot.conn{background:#3b7dd8}.dot.ttfb{background:#d63c3c}.dot.recv{background:#189b8d}
.server-cmp{margin-top:10px;padding:9px 12px;border-radius:8px;background:#f4f8fa;border-left:3px solid #147a74;font-size:13.5px;color:#1e3a4f}
.layers-grid{display:grid;grid-template-columns:1fr 1fr;gap:12px}
.layer-card{background:#fff;border:1px solid #dce5ea;border-radius:12px;padding:14px 16px;display:flex;flex-direction:column;gap:8px}
.layer-card.cleared{background:#f9fcfc;border-color:#d8e7e9}
.layer-card.cleared .layer-title{color:#355164}
.layer-card.suspect{background:#fff5f5;border:2px solid #d63636;box-shadow:0 3px 12px rgba(214,54,54,.1);grid-column:1 / -1}
.layer-card.suspect .layer-title{color:#8a1818;font-size:16.5px}
.layer-card.blind_spot,.layer-card.unknown{background:#fffdf6;border:1px solid #e6c678}
.layer-head{display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap}
.layer-title{font-weight:700;font-size:15px;color:#142e42}
.layer-num{display:inline-flex;align-items:center;justify-content:center;width:22px;height:22px;border-radius:999px;background:#e4edf1;color:#2c4a60;font-size:12px;font-weight:700;margin-right:7px}
.layer-card.suspect .layer-num{background:#d63636;color:#fff}
.layer-card.cleared .layer-num{background:#d7f2eb;color:#0a5c53}
.layer-summary{font-size:14px;color:#1d394e;font-weight:550;margin:0}
.layer-card.cleared .layer-summary{color:#496477;font-weight:450}
.layer-ev{font-size:12.5px;color:#536b7e;background:rgba(255,255,255,.72);padding:7px 10px;border-radius:7px;border:1px solid #e7eff3;overflow-wrap:anywhere}
.layer-card.suspect .layer-ev{background:#fff;border-color:#f3c8c8;color:#4a2525}
.subchecks{list-style:none;margin:4px 0 0;padding:10px 12px;background:#fff;border:1px solid #f2c9c9;border-radius:8px;display:grid;grid-template-columns:1fr 1fr;gap:6px 14px;font-size:13px}
.subchecks li{display:flex;align-items:flex-start;gap:6px;line-height:1.45}
.sub-ok{color:#0e675e}.sub-bad{color:#a82222;font-weight:650}.sub-warn{color:#8c5d11}
ul.clean{margin:8px 0;padding-left:20px}ul.clean li{margin:6px 0}
.action-card{background:linear-gradient(180deg,#f1fbf8 0%,#fff 72%);border:2px solid #147a74;border-left:5px solid #147a74;border-radius:12px;padding:16px 18px;box-shadow:0 2px 10px rgba(20,122,116,.07)}
.action-card.urgent{background:linear-gradient(180deg,#fff8f3 0%,#fff 72%);border-color:#e0a44b;border-left-color:#c93b3b;box-shadow:0 2px 10px rgba(201,59,59,.07)}
.action-list{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:10px}
.action-item{display:flex;align-items:flex-start;gap:12px;padding:12px 14px;background:#fff;border:1px solid #e1eaee;border-radius:10px}
.action-item.primary{border-color:#ecc2c2;background:#fffbfb}
.action-num{flex:0 0 auto;display:inline-flex;align-items:center;justify-content:center;width:24px;height:24px;border-radius:999px;background:#147a74;color:#fff;font-size:12.5px;font-weight:700;margin-top:1px}
.action-item.primary .action-num{background:#c93b3b}
.action-body{min-width:0;flex:1}
.action-title{display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-size:15px;font-weight:700;color:#142e42;margin-bottom:4px}
.action-desc{font-size:14px;color:#2c485e;line-height:1.55}
section{display:grid;grid-template-columns:1fr 1fr;gap:14px}article,.pane{background:white;border:1px solid #dce5ea;border-radius:12px;padding:18px}
article{min-width:0}article p{font-size:28px;font-weight:650;line-height:1.3;margin:6px 0 0}
article p.bad{color:#b52626}article p.ok{color:#0e675e}
svg{display:block;width:100%;height:82px;margin:8px 0;color:#0a8378}article:nth-child(even) svg{color:#4364b0}
.pane{overflow:auto;padding:4px 12px}table{border-collapse:collapse;width:100%;white-space:nowrap;text-align:left}
table.wrap{white-space:normal}
table.wrap td{overflow-wrap:anywhere}
th.num,td.num{text-align:right;white-space:nowrap;font-variant-numeric:tabular-nums}
.peer{display:block;color:#627b8d;font-size:12px;margin-top:2px}
td,th{padding:11px 10px;font-size:14px;font-variant-numeric:tabular-nums}th{color:#456079}
td{border-top:1px solid #e3ebed}
details.appendix{background:#fff;border:1px solid #dce5ea;border-radius:12px;margin-top:22px;padding:12px 16px}
details.appendix summary{cursor:pointer;font-weight:650;color:#27445a;font-size:14.5px;list-style:none;display:flex;justify-content:space-between;align-items:center}
details.appendix summary::-webkit-details-marker{display:none}
details.appendix[open] summary{padding-bottom:10px;border-bottom:1px solid #e5edf1;margin-bottom:10px}
details.sub-details{background:#f8fbfc;border:1px solid #dce5ea;border-radius:10px;margin-top:10px;padding:10px 14px}
details.sub-details summary{cursor:pointer;font-weight:600;color:#2c4a60;font-size:13.5px;list-style:none;display:flex;justify-content:space-between;align-items:center}
details.sub-details summary::-webkit-details-marker{display:none}
details.sub-details[open] summary{padding-bottom:8px;border-bottom:1px solid #e5edf1;margin-bottom:8px}
.step-trace-card{background:#fff;border:1px solid #dce5ea;border-radius:12px;padding:14px 16px;margin-top:12px}
.step-trace-card .pane{border:none;padding:4px 0 0;margin-top:6px}
footer{margin-top:24px}
@media(max-width:720px){section,.tri-grid,.layers-grid,.subchecks{grid-template-columns:1fr}main{padding:15px}}
@media print{article,.pane,.hero,.layer-card,.bar-card{break-inside:avoid}main{padding:0}td,th{font-size:11px;padding:5px}}
"#;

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

fn html_shell(title: &str, body: &str, lang: Lang) -> String {
    format!(
        r#"<!doctype html><html lang="{}"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><title>{}</title><style>{STYLE}</style><main>{body}</main></html>"#,
        lang.html_lang(),
        escape_html(title)
    )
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

fn l0_card(name: &str, item: Option<&Value>, lang: Lang) -> String {
    let title = format!(
        "<strong>{} <small> / {}</small></strong>",
        i18n::metric_label(name, lang),
        i18n::metric_unit(name, lang)
    );
    let Some(it) = item else {
        return format!(
            "<article>{title}<p>{}</p></article>",
            i18n::rpt("l0_no_complete", lang)
        );
    };
    if it["peak"].is_null() {
        return format!(
            "<article>{title}<p>{}</p></article>",
            i18n::rpt("l0_no_complete", lang)
        );
    }
    let at_raw = it.get("peak_at").and_then(|v| v.as_str()).unwrap_or("");
    let at = at_raw.replace('T', " ");
    let at_short: String = at.chars().take(19).collect();
    let vals: Vec<Option<f64>> = it["values"]
        .as_array()
        .map(|a| a.iter().map(|v| v.as_f64()).collect())
        .unwrap_or_default();
    format!(
        r#"<article>{title}<p>{} <small>{}</small></p><small>{} {} UTC</small>{}<div class="line"><span>P95 {}</span><span>{} {} / {}</span></div></article>"#,
        fmt_val(&it["peak"]),
        i18n::rpt("l0_peak_lbl", lang),
        i18n::rpt("l0_first_peak", lang),
        escape_html(&at_short),
        chart_svg(&vals),
        fmt_val(&it["p95"]),
        i18n::rpt("l0_valid_pts", lang),
        it["observed"].as_i64().unwrap_or(0),
        it["expected"].as_i64().unwrap_or(0),
    )
}

fn replica_row(replica: &Value, ranged: bool) -> String {
    let mut cells: Vec<String> = vec![replica["id"].as_str().unwrap_or("—").to_string()];
    if !ranged {
        let ts = replica["timestamp"]
            .as_str()
            .unwrap_or("—")
            .replace("+00:00", "Z");
        cells.push(ts);
        cells.push(replica["window"].as_str().unwrap_or("—").to_string());
    }
    for name in ["cpu", "memory"] {
        let st = replica.get(name);
        let ratio = st
            .and_then(|s| s.get("peak_percent_of_limit"))
            .and_then(|v| v.as_f64());
        cells.push(fmt_num(
            st.and_then(|s| s.get("peak")).and_then(|v| v.as_f64()),
        ));
        cells.push(match ratio {
            Some(r) => format!("{}%", fmt_num(Some(r))),
            None => "—".into(),
        });
        if ranged {
            cells.push(match st {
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
    format!(
        "<tr>{}</tr>",
        cells
            .iter()
            .enumerate()
            .map(|(idx, c)| {
                if idx < text_cols {
                    format!("<td>{}</td>", escape_html(c))
                } else {
                    format!(r#"<td class="num">{}</td>"#, escape_html(c))
                }
            })
            .collect::<String>()
    )
}

fn deployment_panel(summary: &Value, lang: Lang) -> String {
    let Some(dep) = summary.get("deployment").filter(|v| v.is_object()) else {
        return String::new();
    };
    let mut rows = String::new();
    for metric in ["cpu", "memory"] {
        rows.push_str(&format!(
            r#"<tr><td>{} / {}</td><td class="num">{}</td><td class="num">{}</td></tr>"#,
            i18n::metric_label(metric, lang),
            i18n::metric_unit(metric, lang),
            fmt_val(&dep["requests"][metric]),
            fmt_val(&dep["limits"][metric]),
        ));
    }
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
    format!(
        r#"<h2>{} {}</h2><div class="line"><strong>{summary_line}</strong><small>{}</small></div><div class="pane"><table><thead><tr><th>{}</th><th class="num">Request</th><th class="num">Limit</th></tr></thead><tbody>{rows}</tbody></table></div><small>{detail}</small>"#,
        i18n::rpt("l0_dep_heading", lang),
        escape_html(dep["revision"].as_str().unwrap_or("")),
        escape_html(dep["collected_at"].as_str().unwrap_or("")),
        i18n::rpt("l0_dep_template_col", lang),
    )
}

fn endpoint_shares_panel(summary: &Value, lang: Lang) -> String {
    let Some(shares) = summary
        .get("diagnostics")
        .and_then(|d| d.get("read_endpoint_shares"))
        .and_then(|v| v.as_array())
    else {
        return String::new();
    };
    if shares.is_empty() {
        return String::new();
    }
    let mut rows = String::new();
    for item in shares {
        let pct_txt = match item.get("share").and_then(|v| v.as_f64()) {
            Some(s) => format!("{}%", fmt_num(Some(s * 100.0))),
            None => "—".into(),
        };
        let weight = item
            .get("suggested_weight")
            .and_then(|v| v.as_i64())
            .map_or_else(|| "—".into(), |w| w.to_string());
        rows.push_str(&format!(
            r#"<tr><td>{}</td><td><code>{}</code></td><td class="num">{}</td><td class="num">{}</td><td class="num"><strong>{weight}</strong></td></tr>"#,
            escape_html(item["method"].as_str().unwrap_or("")),
            escape_html(item["uri"].as_str().unwrap_or("")),
            fmt_val(&item["requests"]),
            escape_html(&pct_txt),
        ));
    }
    format!(
        r#"<h2>{}</h2><div class="pane"><table class="wrap"><thead>{}</thead><tbody>{rows}</tbody></table></div><small>{}</small>"#,
        i18n::rpt("l0_ep_heading", lang),
        i18n::rpt("l0_ep_cols", lang),
        i18n::rpt("l0_ep_note", lang),
    )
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

    let (caption, mut body) = if let Some(r) = range {
        let cap = i18n::rpt_l0_range_caption(
            &utc_str(r["start"].as_i64().unwrap_or(0)),
            &utc_str(r["end"].as_i64().unwrap_or(0)),
            r["step_seconds"].as_i64().unwrap_or(0),
            lang,
        );
        let cards: String = ["cpu", "memory", "qps", "backlog"]
            .iter()
            .map(|k| l0_card(k, summary["service"].get(*k), lang))
            .collect();
        let coverage = if history {
            i18n::rpt("l0_cov_hist", lang)
        } else {
            i18n::rpt("l0_cov_range", lang)
        };
        let b = format!(
            "<h2>{}</h2><section>{cards}</section><small>{}</small>",
            i18n::rpt("l0_service_heading", lang),
            i18n::rpt_l0_agg_note(coverage, lang),
        );
        (cap, b)
    } else {
        (
            i18n::rpt("l0_snap_caption", lang).to_string(),
            String::new(),
        )
    };

    if history {
        body.push_str(&format!(
            "<br><small>{}</small>",
            i18n::rpt("l0_hist_note", lang)
        ));
    }

    let gaps: Vec<&str> = summary["gaps"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .map(|m| i18n::metric_label(m, lang))
                .collect()
        })
        .unwrap_or_default();
    let notice = if !gaps.is_empty() {
        i18n::rpt_l0_gaps_notice(&gaps.join(i18n::list_sep(lang)), lang)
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
    let columns: String = headings
        .iter()
        .enumerate()
        .map(|(idx, h)| {
            if idx < text_cols {
                format!("<th>{h}</th>")
            } else {
                format!(r#"<th class="num">{h}</th>"#)
            }
        })
        .collect();
    let rows: String = summary["replicas"]
        .as_array()
        .map(|a| a.iter().map(|r| replica_row(r, ranged)).collect())
        .unwrap_or_default();
    let rep_count = summary["replicas"].as_array().map(|a| a.len()).unwrap_or(0);
    let order_label = if summary.get("deployment").is_some_and(|v| v.is_object()) {
        i18n::rpt("l0_order_pod", lang)
    } else {
        i18n::rpt("l0_order_cfg", lang)
    };
    let subline = i18n::rpt_l0_replicas_sub(
        &escape_html(target["environment"].as_str().unwrap_or("")),
        &escape_html(target["revision"].as_str().unwrap_or("")),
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

    let content = format!(
        r#"<header><div class="line"><div><b class="brand">{BRAND}</b> / L0</div><strong>{}</strong></div><h1>{} · {title_suffix}</h1>{subline}<br><small>{caption}</small></header>{}{notice}{body}<h2>{}</h2><div class="pane"><table><thead><tr>{columns}</tr></thead><tbody>{rows}</tbody></table></div><small>{limits_note}</small>{}<footer>{}<br><span class="brand">{BRAND}</span> · {} {}</footer>"#,
        escape_html(&i18n::source_label(
            summary["source"].as_str().unwrap_or(""),
            lang
        )),
        escape_html(target["service"].as_str().unwrap_or("")),
        deployment_panel(summary, lang),
        i18n::rpt("l0_replicas_heading", lang),
        endpoint_shares_panel(summary, lang),
        i18n::rpt("l0_footer_note", lang),
        i18n::rpt("run_id_lbl", lang),
        escape_html(summary["run"].as_str().unwrap_or("")),
    );
    html_shell(
        &format!(
            "{BRAND} · {title_suffix} · {}",
            target["service"].as_str().unwrap_or("")
        ),
        &content,
        lang,
    )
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
    let missing: Vec<&str> = svc_diag["capability_coverage"]
        .as_object()
        .map(|cap_cov| {
            cap_cov
                .iter()
                .filter(|(_, ok)| !ok.as_bool().unwrap_or(false))
                .map(|(k, _)| i18n::cap_label(k, lang))
                .collect()
        })
        .unwrap_or_default();
    let items = i18n::rpt_subchecks(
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

fn render_l2_lifecycle_panel(facts: &Value, lang: Lang) -> String {
    let Some(wl) = facts.get("write_lifecycle").filter(|v| v.is_object()) else {
        return String::new();
    };
    let probe = &wl["misrouting_probe"];
    let drain = &wl["drain"];
    let cln = &wl["cleanup"];
    let res = &wl["residue_check"];
    let sub_lat = &wl["submit_latency_ms"];
    let comp_lat = &wl["completion_latency_ms"];

    let stage_card = |num: usize, title: &str, passed: Option<bool>, detail: &str| -> String {
        let (st_txt, st_tone, cls) = match passed {
            Some(true) => (i18n::rpt("l2_pass", lang), "ok", "cleared"),
            Some(false) => (i18n::rpt("l2_fail", lang), "bad", "suspect"),
            None => (i18n::rpt("l2_skip", lang), "warn", "unknown"),
        };
        format!(
            r#"<div class="layer-card {cls}"><div class="layer-head"><div class="layer-title"><span class="layer-num">{num}</span>{}</div>{}</div><p class="layer-summary">{}</p></div>"#,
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
    if let Some(iso) = wl.get("isolation_dependencies").and_then(|v| v.as_object()) {
        let sorted: BTreeMap<&String, &Value> = iso.iter().collect();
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
    let dep_table = if !dep_rows.is_empty() {
        format!(
            r#"<div class="pane" style="margin-top:12px"><table><thead>{}</thead><tbody>{dep_rows}</tbody></table></div>"#,
            i18n::rpt("l2_iso_cols", lang)
        )
    } else {
        String::new()
    };

    let worker_card = if let Some(ws) = wl.get("worker_concurrency").filter(|v| v.is_object()) {
        let st = ws["status"].as_str().unwrap_or("healthy");
        let (st_txt, st_tone, cls) = i18n::rpt_l2_worker_meta(st, lang);
        let detail = i18n::rpt_l2_worker_detail(
            st,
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
        );
        format!(
            r#"<div class="layer-card {cls}" style="margin-top:12px"><div class="layer-head"><div class="layer-title"><span class="layer-num">5</span>{}</div>{}</div><p class="layer-summary">{}</p></div>"#,
            escape_html(i18n::rpt_l2_worker_title(lang)),
            badge(st_txt, st_tone),
            escape_html(&detail),
        )
    } else {
        String::new()
    };

    let cards = format!(
        "{}{}{}{}",
        stage_card(1, i18n::rpt("l2_s1", lang), probe_passed, &probe_detail),
        stage_card(2, i18n::rpt("l2_s2", lang), Some(term_ok_all), &term_detail),
        stage_card(3, i18n::rpt("l2_s3", lang), drained, &drain_detail),
        stage_card(
            4,
            i18n::rpt("l2_s4", lang),
            Some(cln_res_ok),
            &cln_res_detail
        ),
    );
    format!(
        r#"<h2>{}</h2><div class="layers-grid">{cards}</div>{worker_card}{mock_warn}{dep_table}"#,
        i18n::rpt("l2_heading", lang)
    )
}

fn render_runtime_params_panel(facts: &Value, lang: Lang) -> String {
    let Some(obj) = facts.get("runtime_params").and_then(|v| v.as_object()) else {
        return String::new();
    };
    if obj.is_empty() {
        return String::new();
    }
    let chips: String = obj
        .iter()
        .map(|(k, v)| {
            format!(
                r#"<span class="badge" style="margin:3px 6px 3px 0;font-weight:500"><code>{}</code> = <strong>{}</strong></span>"#,
                escape_html(k),
                escape_html(v.as_str().unwrap_or("")),
            )
        })
        .collect();
    format!(
        r#"<h2>{}</h2><div class="pane" style="padding:12px 16px;display:flex;flex-wrap:wrap;align-items:center">{chips}</div>"#,
        escape_html(i18n::rpt("diag_params_h", lang)),
    )
}

fn render_tuning_panel(diagnosis: &Value, lang: Lang) -> String {
    let Some(items) = diagnosis
        .get("tuning_recommendations")
        .and_then(|v| v.as_array())
    else {
        return String::new();
    };
    if items.is_empty() {
        return String::new();
    }
    let mut cards = String::new();
    for (idx, item) in items.iter().enumerate() {
        let cat = item["category"].as_str().unwrap_or("");
        let dir = item["direction"].as_str().unwrap_or("optimize");
        let (dir_lbl, dir_tone) = i18n::tuning_direction_meta(dir, lang);
        let cls = if dir == "hold" { "suspect" } else { "unknown" };
        let title = i18n::tuning_category_label(cat, lang);
        let summary = item["summary"].as_str().unwrap_or("");
        let knobs = item["typical_knobs"].as_str().unwrap_or("");
        let guardrails = item["guardrails"].as_str().unwrap_or("");
        let ev_txt: String = item["evidence"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ")
            })
            .unwrap_or_default();
        let target_html = if let Some(sv) = item.get("suggested_value").filter(|v| v.is_object()) {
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
                let val_txt = i18n::rpt_tuning_target_val(per_r, &range_txt, total, reps, lang);
                format!(
                    r#"<div class="layer-ev"><strong>{}</strong>: {}</div>"#,
                    escape_html(i18n::rpt("tuning_target_lbl", lang)),
                    escape_html(&val_txt),
                )
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let ev_html = if !ev_txt.is_empty() {
            format!(
                r#"<div class="layer-ev"><strong>{}</strong>: {}</div>"#,
                escape_html(i18n::rpt("tuning_ev_lbl", lang)),
                escape_html(&ev_txt),
            )
        } else {
            String::new()
        };
        let knobs_html = if !knobs.is_empty() {
            format!(
                r#"<div class="layer-ev"><strong>{}</strong>: {}</div>"#,
                escape_html(i18n::rpt("tuning_knobs_lbl", lang)),
                escape_html(knobs),
            )
        } else {
            String::new()
        };
        let guard_html = if !guardrails.is_empty() {
            format!(
                r#"<div class="layer-ev"><strong>{}</strong>: {}</div>"#,
                escape_html(i18n::rpt("tuning_guard_lbl", lang)),
                render_inline_code_html(guardrails),
            )
        } else {
            String::new()
        };
        cards.push_str(&format!(
            r#"<div class="layer-card {cls}"><div class="layer-head"><div class="layer-title"><span class="layer-num">{}</span>{}</div>{}</div><p class="layer-summary">{}</p>{target_html}{ev_html}{knobs_html}{guard_html}</div>"#,
            idx + 1,
            escape_html(title),
            badge(dir_lbl, dir_tone),
            render_inline_code_html(summary),
        ));
    }
    format!(
        r#"<h2>{} <small>{}</small></h2><div class="layers-grid">{cards}</div>"#,
        escape_html(i18n::rpt("diag_tuning_h", lang)),
        escape_html(i18n::rpt("diag_tuning_sub", lang)),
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

fn render_trace_breakdown_panel(facts: &Value, lang: Lang) -> String {
    let Some(tb) = facts.get("trace_breakdown").filter(|v| v.is_object()) else {
        return String::new();
    };
    let empty_vec = Vec::new();
    let top_spans = tb["top_spans"].as_array().unwrap_or(&empty_vec);
    let traces = tb["traces"].as_array().unwrap_or(&empty_vec);
    let slow_traces = tb["slow_traces"].as_array().unwrap_or(&empty_vec);
    if top_spans.is_empty() && slow_traces.is_empty() && traces.is_empty() {
        return String::new();
    }

    let backend = tb["backend"].as_str().unwrap_or("");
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
                i18n::rpt_trace_bar_hdr(backend, found, queried, total_spans, lang)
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
            s_rows.push_str(&format!(
                r#"<tr><td><code>{}</code></td><td>{}</td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td><td>{top_sp_html}</td></tr>"#,
                escape_html(tr["trace_id"].as_str().unwrap_or("")),
                escape_html(tr["step"].as_str().unwrap_or("")),
                escape_html(&status_txt),
                fmt_val_1(&tr["duration_ms"]),
                fmt_val_1(&tr["ttfb_ms"]),
                escape_html(&span_cnt),
            ));
        }
        if !top_spans.is_empty() {
            html.push_str(&format!(
                r#"<details class="sub-details"><summary><span>{}</span><small>{}</small></summary><div class="pane"><table class="wrap trace-samples"><thead>{}</thead><tbody>{s_rows}</tbody></table></div></details>"#,
                escape_html(&i18n::rpt_trace_samples_summary(shown_cnt, lang)),
                i18n::rpt("app_toggle", lang),
                i18n::rpt("trace_samples_cols", lang),
            ));
        } else {
            html.push_str(&format!(
                r#"<div class="pane" style="margin-top:10px"><table class="wrap trace-samples"><thead>{}</thead><tbody>{s_rows}</tbody></table></div>"#,
                i18n::rpt("trace_samples_cols", lang),
            ));
        }
    }

    html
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
    let hero_html = format!(
        r#"<div class="hero {hero_tone}"><div class="hero-kicker">{}</div><div class="hero-title">{}</div><p class="hero-desc">{}</p><div class="tri-grid"><div class="tri-item"><strong>{}</strong><div class="tri-val {can_hold_tone}">{}</div><span>{}</span></div><div class="tri-item"><strong>{}</strong><div class="tri-val {scale_tone}">{}</div><span>{}</span></div><div class="tri-item"><strong>{}</strong><div class="tri-val">{next_hdr}</div><span>{}</span></div></div>{hero_note}</div>"#,
        escape_html(&hero_kicker),
        escape_html(&hero_title),
        render_inline_code_html(&hero_desc),
        i18n::rpt("diag_q1", lang),
        escape_html(&can_hold_val),
        escape_html(&can_hold_desc),
        i18n::rpt("diag_q2", lang),
        escape_html(scale_title),
        escape_html(&scale_desc),
        i18n::rpt("diag_q3", lang),
        escape_html(&next_step),
    );

    let breakdown_html = render_latency_breakdown(facts, lang);
    let params_html = render_runtime_params_panel(facts, lang);
    let tuning_html = render_tuning_panel(diagnosis, lang);
    let l3_html = render_l3_chain_panel(facts, lang);
    let l2_html = render_l2_lifecycle_panel(facts, lang);
    let by_step_html = render_by_step_panel(facts, max_p95_limit, lang);
    let trace_html = render_trace_breakdown_panel(facts, lang);

    let layer_html = if !layers.is_empty() {
        let mut l_cards = String::new();
        let mut cleared_cnt = 0;
        let mut suspect_cnt = 0;
        for (idx, item) in layers.iter().enumerate() {
            let st_key = item["status"].as_str().unwrap_or("");
            if st_key == "cleared" {
                cleared_cnt += 1;
            } else if st_key == "suspect" {
                suspect_cnt += 1;
            }
            let (st_text, st_tone) = i18n::layer_status_meta(st_key, lang);
            let l_key = item["layer"].as_str().unwrap_or("");
            let sub_html = if l_key == "app_runtime_and_dependencies" {
                let ingress_q = facts["timing_shares"]["ingress_queued"]
                    .as_bool()
                    .unwrap_or(false);
                render_app_subchecks(facts, st_key == "suspect", ingress_q, lang)
            } else {
                String::new()
            };
            l_cards.push_str(&format!(
                r#"<div class="layer-card {}"><div class="layer-head"><div class="layer-title"><span class="layer-num">{}</span>{}</div>{}</div><p class="layer-summary">{}</p><div class="layer-ev">{}</div>{sub_html}</div>"#,
                escape_html(st_key),
                idx + 1,
                escape_html(i18n::layer_label(l_key, lang)),
                badge(st_text, st_tone),
                escape_html(item["summary"].as_str().unwrap_or("")),
                escape_html(item["evidence"].as_str().unwrap_or("")),
            ));
        }
        format!(
            r#"{}<div class="layers-grid">{l_cards}</div>"#,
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
    let retest_items: String = retest
        .iter()
        .enumerate()
        .map(|(idx, r)| {
            let is_primary = idx == 0 && is_urgent;
            let item_cls = if is_primary {
                "action-item primary"
            } else {
                "action-item"
            };
            let tag = if is_primary {
                badge(i18n::rpt("act_badge_priority", lang), "bad")
            } else if idx == 0 {
                badge(i18n::rpt("act_badge_next", lang), "ok")
            } else {
                badge(i18n::rpt("act_badge_followup", lang), "warn")
            };
            format!(
                r#"<li class="{item_cls}"><span class="action-num">{}</span><div class="action-body"><div class="action-title"><span>{}</span>{tag}</div><div class="action-desc">{}</div></div></li>"#,
                idx + 1,
                escape_html(i18n::action_label(r["action"].as_str().unwrap_or(""), lang)),
                render_inline_code_html(r["reason"].as_str().unwrap_or("")),
            )
        })
        .collect();

    let ce_rows: String = if ces.is_empty() {
        i18n::rpt("app_ce_empty", lang).into()
    } else {
        ces.iter()
            .map(|item| {
                let sev = item["severity"].as_str().unwrap_or("");
                let (sev_lbl, sev_tone) = i18n::severity_meta(sev, lang);
                format!(
                    "<tr><td><code>{}</code></td><td>{}</td><td>{}</td></tr>",
                    escape_html(item["code"].as_str().unwrap_or("")),
                    badge(sev_lbl, sev_tone),
                    escape_html(item["message"].as_str().unwrap_or("")),
                )
            })
            .collect()
    };

    let hyp_items: String = if hyps.is_empty() {
        i18n::rpt("app_hyp_empty", lang).into()
    } else {
        hyps.iter()
            .map(|h| {
                format!(
                    "<li><strong>{}</strong> ({}): {}</li>",
                    escape_html(i18n::hyp_label(h["code"].as_str().unwrap_or(""), lang)),
                    escape_html(i18n::conf_label(
                        h["confidence"].as_str().unwrap_or(""),
                        lang
                    )),
                    render_inline_code_html(h["summary"].as_str().unwrap_or("")),
                )
            })
            .collect()
    };

    let gap_strs: Vec<&str> = gaps.iter().filter_map(|v| v.as_str()).collect();
    let gaps_note = if !gap_strs.is_empty() {
        i18n::rpt_gaps_list(&escape_html(&gap_strs.join(i18n::list_sep(lang))), lang)
    } else {
        i18n::rpt("app_gaps_none", lang).into()
    };
    let open_attr = if verdict == "invalid_measurement" && primary_hyp.is_none() {
        " open"
    } else {
        ""
    };
    let appendix_html = format!(
        r#"<details class="appendix"{open_attr}><summary><span>{}</span><small>{}</small></summary><h3>{}</h3><div class="pane"><table class="wrap"><thead>{}</thead><tbody>{ce_rows}</tbody></table></div>{gaps_note}<h3>{}</h3><ul class="clean">{hyp_items}</ul></details>"#,
        i18n::rpt_appendix_summary(ces.len(), gaps.len(), hyps.len(), lang),
        i18n::rpt("app_toggle", lang),
        i18n::rpt("app_ce_h", lang),
        i18n::rpt("app_ce_cols", lang),
        i18n::rpt("app_hyp_h", lang),
    );

    let status_lbl =
        i18n::exec_status_label(facts["execution_status"].as_str().unwrap_or(""), lang);
    let subline = i18n::rpt_diag_subline(
        &escape_html(target["environment"].as_str().unwrap_or("")),
        escape_html(status_lbl).as_str(),
        &escape_html(&win_text),
        lang,
    );
    let footer_meta = i18n::rpt_diag_footer_meta(
        &escape_html(target["revision"].as_str().unwrap_or("—")),
        &escape_html(diagnosis["run"].as_str().unwrap_or("unknown")),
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

    let body = format!(
        r#"<header><div class="line"><div><b class="brand">{BRAND}</b> / {}</div>{}</div><h1>{} · {}</h1><small>{subline}</small></header>{hero_html}{cards}{params_html}{l3_html}{l2_html}{breakdown_html}{by_step_html}{trace_html}{layer_html}{tuning_html}<h2>{}</h2><div class="{action_card_cls}"><ol class="action-list">{retest_items}</ol></div>{charts_html}{appendix_html}<footer>{}<br><span class="brand">{BRAND}</span> · {footer_meta}</footer>"#,
        i18n::diag_level_label(diag_level, lang),
        badge(v_label, v_tone),
        escape_html(target["service"].as_str().unwrap_or("")),
        escape_html(diagnosis["scenario"].as_str().unwrap_or("")),
        i18n::rpt("retest_heading", lang),
        i18n::rpt("diag_footer", lang),
    );
    html_shell(
        &format!(
            "{BRAND} · {} · {}",
            i18n::diag_title_mid(diag_level, lang),
            target["service"].as_str().unwrap_or("")
        ),
        &body,
        lang,
    )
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
    let kind_label = if comparison["comparison_kind"].as_str() == Some("same_revision_repeat") {
        i18n::rpt("cmp_kind_repeat", lang)
    } else {
        i18n::rpt("cmp_kind_cross", lang)
    };

    let banner = if !comparable {
        let block_list: String = comp["blocking"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|i| {
                        format!(
                            "<li><strong>{}</strong> ({}): {}</li>",
                            escape_html(i["code"].as_str().unwrap_or("")),
                            escape_html(i18n::dim_label(
                                i["dimension"].as_str().unwrap_or(""),
                                lang
                            )),
                            escape_html(i["message"].as_str().unwrap_or("")),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        format!(
            r#"<aside class="danger"><strong>{}</strong><ul class="clean">{block_list}</ul></aside>"#,
            i18n::rpt("cmp_banner_nc", lang)
        )
    } else if verdict == "regressed" {
        let reg_list: String = comparison["regressions"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|r| {
                        format!(
                            "<li><strong>{}</strong>: {}</li>",
                            escape_html(r["code"].as_str().unwrap_or("")),
                            escape_html(r["message"].as_str().unwrap_or("")),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        format!(
            r#"<aside class="danger"><strong>{}</strong><ul class="clean">{reg_list}</ul></aside>"#,
            i18n::rpt("cmp_banner_reg", lang)
        )
    } else {
        format!(
            r#"<aside class="ok"><strong>{}</strong></aside>"#,
            i18n::rpt("cmp_banner_ok", lang)
        )
    };

    let caveat_box = match comp["caveats"].as_array() {
        Some(cavs) if !cavs.is_empty() => {
            let c_list: String = cavs
                .iter()
                .map(|c| {
                    format!(
                        "<li><strong>{}</strong>: {}</li>",
                        escape_html(c["code"].as_str().unwrap_or("")),
                        escape_html(c["message"].as_str().unwrap_or("")),
                    )
                })
                .collect();
            format!(
                r#"<aside><strong>{}</strong><ul class="clean">{c_list}</ul></aside>"#,
                i18n::rpt("cmp_caveat_hdr", lang)
            )
        }
        _ => String::new(),
    };

    let mut dim_rows = String::new();
    if let Some(dims) = comp["dimensions"].as_array() {
        for dim in dims {
            let st = dim["status"].as_str().unwrap_or("");
            let tone = match st {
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
            dim_rows.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape_html(i18n::dim_label(
                    dim["dimension"].as_str().unwrap_or(""),
                    lang
                )),
                badge(st, tone),
                escape_html(&dim["baseline"].to_string()),
                escape_html(&dim["candidate"].to_string()),
                escape_html(&notes),
            ));
        }
    }

    let mut delta_rows = String::new();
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
        let tone = match st {
            "improved" => "ok",
            "regressed" => "bad",
            "not_evaluated" => "warn",
            _ => "",
        };
        delta_rows.push_str(&format!(
            r#"<tr><td>{}</td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td><td>{}</td></tr>"#,
            escape_html(i18n::delta_label(key, lang)),
            fmt_val(&item["baseline"]),
            fmt_val(&item["candidate"]),
            escape_html(&delta),
            escape_html(&ratio),
            badge(st, tone),
        ));
    }

    let imp_html: String = match comparison["improvements"].as_array() {
        Some(imps) if !imps.is_empty() => imps
            .iter()
            .map(|i| {
                format!(
                    "<li><strong>{}</strong>: {}</li>",
                    escape_html(i["code"].as_str().unwrap_or("")),
                    escape_html(i["message"].as_str().unwrap_or("")),
                )
            })
            .collect(),
        _ => i18n::rpt("cmp_imp_empty", lang).into(),
    };

    let retest_html: String = comparison["retest_plan"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| {
                    format!(
                        "<li><strong>{}</strong>: {}</li>",
                        escape_html(r["action"].as_str().unwrap_or("")),
                        escape_html(r["reason"].as_str().unwrap_or("")),
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    let ref_note = if !comparable {
        i18n::rpt("cmp_ref_nc", lang)
    } else {
        i18n::rpt("cmp_ref_ok", lang)
    };
    let subline = i18n::rpt_cmp_subline(
        &escape_html(base["target"]["environment"].as_str().unwrap_or("")),
        &escape_html(base["scenario"].as_str().unwrap_or("")),
        &escape_html(base["run"].as_str().unwrap_or("unknown")),
        &escape_html(base["verdict"].as_str().unwrap_or("")),
        &escape_html(cand["run"].as_str().unwrap_or("unknown")),
        &escape_html(cand["verdict"].as_str().unwrap_or("")),
        lang,
    );

    let cmp_level = comparison
        .get("level")
        .and_then(|v| v.as_str())
        .map(|s| if s == "L1.5" { "L1" } else { s })
        .unwrap_or("L1");

    let param_section = match comparison
        .get("parameter_changes")
        .and_then(|v| v.as_array())
    {
        Some(pchanges) if !pchanges.is_empty() => {
            let mut rows = String::new();
            for item in pchanges {
                let st = item["status"].as_str().unwrap_or("unchanged");
                let (st_lbl, st_tone) = match st {
                    "changed" => (i18n::rpt("param_changed", lang), "warn"),
                    "added" => (i18n::rpt("param_added", lang), "ok"),
                    "removed" => (i18n::rpt("param_removed", lang), "bad"),
                    _ => (i18n::rpt("param_unchanged", lang), ""),
                };
                rows.push_str(&format!(
                    r#"<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td></tr>"#,
                    escape_html(item["key"].as_str().unwrap_or("")),
                    escape_html(item["baseline"].as_str().unwrap_or("—")),
                    escape_html(item["candidate"].as_str().unwrap_or("—")),
                    badge(st_lbl, st_tone),
                ));
            }
            format!(
                r#"<h2>{}</h2><div class="pane"><table><thead>{}</thead><tbody>{rows}</tbody></table></div>"#,
                escape_html(i18n::rpt("cmp_param_h", lang)),
                i18n::rpt("cmp_param_cols", lang),
            )
        }
        _ => String::new(),
    };

    let body = format!(
        r#"<header><div class="line"><div><b class="brand">{BRAND}</b> / {} · {}</div>{}</div><h1>{} · {} → {}</h1>{subline}</header>{banner}{caveat_box}<h2>{}</h2><div class="pane"><table><thead>{}</thead><tbody>{dim_rows}</tbody></table></div>{param_section}<h2>{}</h2>{ref_note}<div class="pane"><table><thead>{}</thead><tbody>{delta_rows}</tbody></table></div><h2>{}</h2><div class="pane"><ul class="clean">{imp_html}</ul></div><h2>{}</h2><div class="pane"><ul class="clean">{retest_html}</ul></div><footer>{}<br><span class="brand">{BRAND}</span> · {}</footer>"#,
        escape_html(cmp_level),
        escape_html(kind_label),
        badge(v_label, v_tone),
        escape_html(base["target"]["service"].as_str().unwrap_or("")),
        escape_html(base["target"]["revision"].as_str().unwrap_or("")),
        escape_html(cand["target"]["revision"].as_str().unwrap_or("")),
        i18n::rpt("cmp_dim_h", lang),
        i18n::rpt("cmp_dim_cols", lang),
        i18n::rpt("cmp_delta_h", lang),
        i18n::rpt("cmp_delta_cols", lang),
        i18n::rpt("cmp_imp_h", lang),
        i18n::rpt("cmp_retest_h", lang),
        i18n::rpt("cmp_footer", lang),
        escape_html(cmp_level),
    );
    html_shell(
        &format!(
            "{BRAND} · {} {} · {}",
            cmp_level,
            i18n::rpt("cmp_title_mid", lang),
            base["target"]["service"].as_str().unwrap_or("")
        ),
        &body,
        lang,
    )
}
