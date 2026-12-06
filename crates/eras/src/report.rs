//! Era report: JSON (machine-readable, with claims) and a self-contained HTML
//! page (no scripts, no external resources).

use serde::{Deserialize, Serialize};
use stratadb_core::{Claim, ClaimBuilder, ClaimKind, Confidence, Evidence, LimitCode, Subject};

use crate::axis::AxisKind;
use crate::fault::Fault;
use crate::scan::ScanOptions;
use crate::table::TableEras;

pub const REPORT_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EraReport {
    pub report_version: u32,
    pub tool_version: String,
    /// Connection label or `offline fixture`. Never a password or full URL.
    pub source: String,
    pub generated_at: String,
    pub options: ScanOptions,
    pub tables: Vec<TableEras>,
    pub faults: Vec<Fault>,
    pub claims: Vec<Claim>,
    pub caveats: Vec<String>,
}

fn split(table: &str) -> (String, String) {
    match table.split_once('.') {
        Some((s, t)) => (s.to_owned(), t.to_owned()),
        None => (String::new(), table.to_owned()),
    }
}

/// Claims for every axis, boundary, fossil and fault. All are INFERRED except
/// a user-selected axis, which is OBSERVED ("the user chose X").
pub fn claims(tables: &[TableEras], faults: &[Fault]) -> Vec<Claim> {
    let mut out = Vec::new();
    for t in tables {
        let (schema, table) = split(&t.table);
        let subject = Subject::Table { schema, table };
        let Some(axis) = &t.axis else { continue };
        let how = axis.reasons.join("; ");
        let ev = Evidence::CatalogFact {
            query_id: "schema.columns".into(),
            description: format!("axis rules: {how}"),
        };
        let b = if axis.user_selected {
            ClaimBuilder::observed(ClaimKind::EraAxis, subject.clone(), "eras.axis")
        } else {
            ClaimBuilder::inferred(
                ClaimKind::EraAxis,
                subject.clone(),
                Confidence::clamped(0.9),
                "eras.axis",
            )
        };
        let mut b = b
            .param("table", &t.table)
            .param("axis", &axis.column)
            .param(
                "how",
                match axis.kind {
                    AxisKind::Timestamp => "timestamp",
                    AxisKind::Uuidv7 => "time encoded in UUIDv7 keys",
                    AxisKind::Serial => "key order, not time",
                },
            )
            .evidence(ev);
        if axis.kind == AxisKind::Serial {
            b = b.caveat(LimitCode::AxisNotTime);
        }
        if axis.kind == AxisKind::Uuidv7 {
            b = b.caveat(LimitCode::Uuidv7GeneratorTime);
        }
        if let Ok(c) = b.build() {
            out.push(c);
        }

        for bd in &t.boundaries {
            let mut b = ClaimBuilder::inferred(
                ClaimKind::EraBoundary,
                subject.clone(),
                Confidence::clamped(bd.confidence),
                "eras.detect",
            )
            .param("table", &t.table)
            .param("lo", &bd.lo_label)
            .param("hi", &bd.hi_label)
            .param("columns", bd.columns.join(", "))
            .caveat(LimitCode::Sampled)
            .caveat(LimitCode::SnapshotDrift)
            .caveat(LimitCode::NoCauses);
            for ch in &bd.changes {
                b = b
                    .evidence(Evidence::Aggregate {
                        query_id: "eras.sample".into(),
                        metric: format!("psi[{}.{:?}]", ch.column, ch.feature),
                        value: ch.effect,
                    })
                    .evidence(Evidence::Aggregate {
                        query_id: "eras.sample".into(),
                        metric: format!("q_adj[{}.{:?}]", ch.column, ch.feature),
                        value: ch.q_adj,
                    });
            }
            if t.plan_from_stats {
                b = b.caveat(LimitCode::StatsStale);
            }
            if axis.kind == AxisKind::Serial {
                b = b.caveat(LimitCode::AxisNotTime);
            }
            if axis.kind == AxisKind::Uuidv7 {
                b = b.caveat(LimitCode::Uuidv7GeneratorTime);
            }
            if let Ok(c) = b.build() {
                out.push(c);
            }
        }
        for f in &t.fossils {
            let b = ClaimBuilder::inferred(
                ClaimKind::EraFossil,
                subject.clone(),
                Confidence::clamped((1.0 - f.q_adj) * 0.7),
                "eras.detect",
            )
            .param("table", &t.table)
            .param("lo", &f.lo_label)
            .param("hi", &f.hi_label)
            .param("columns", f.columns.join(", "))
            .evidence(Evidence::Aggregate {
                query_id: "eras.sample".into(),
                metric: "psi[window vs neighbours]".into(),
                value: f.effect,
            })
            .caveat(LimitCode::Sampled)
            .caveat(LimitCode::NoCauses);
            if let Ok(c) = b.build() {
                out.push(c);
            }
        }
    }
    for f in faults.iter().filter(|f| f.is_fault) {
        let mut b = ClaimBuilder::inferred(
            ClaimKind::CrossTableFault,
            Subject::Database {
                name: String::new(),
            },
            Confidence::clamped(f.confidence),
            "eras.faults",
        )
        .param("n", f.tables.len())
        .param("lo", &f.lo_label)
        .param("hi", &f.hi_label)
        .evidence(Evidence::Aggregate {
            query_id: "eras.faults".into(),
            metric: "chance_probability".into(),
            value: f.chance,
        })
        .caveat(LimitCode::NoCauses);
        for m in &f.members {
            b = b.evidence(Evidence::CatalogFact {
                query_id: "eras.detect".into(),
                description: format!(
                    "{} boundary {} ({})",
                    m.table,
                    m.boundary,
                    m.columns.join(", ")
                ),
            });
        }
        if let Ok(c) = b.build() {
            out.push(c);
        }
    }
    out
}

pub fn default_caveats() -> Vec<String> {
    vec![
        "Boundaries are INFERRED from sampled rows; a weak or short-lived change can be missed, and a reported boundary says what changed, never why.".into(),
        "Each window is read in its own short read-only transaction, so rows changed during the scan can appear inconsistently (snapshot drift).".into(),
        "Values are compared as keyed hashes; labels shown in a live session are fetched again and never stored.".into(),
        "Confidence is a fixed-weight heuristic, not a probability (eras-design.md §2).".into(),
    ]
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

fn strata_svg(t: &TableEras) -> String {
    let w = t.windows.len().max(1) as f64;
    let width = 900.0;
    let x = |i: f64| 10.0 + (width - 20.0) * i / w;
    let mut s =
        format!(r#"<svg viewBox="0 0 {width} 70" width="100%" role="img" aria-label="strata">"#);
    // Era bands between boundaries.
    let mut cuts: Vec<(usize, usize)> = t
        .boundaries
        .iter()
        .map(|b| {
            (
                b.first_window.min(b.last_window),
                b.first_window.max(b.last_window),
            )
        })
        .collect();
    cuts.sort_unstable();
    let mut start = 0usize;
    let colors = [
        "#d8c3a5", "#c2a878", "#a98b5c", "#e3d5b8", "#8e7350", "#cdb791",
    ];
    for (i, (a, b)) in cuts
        .iter()
        .chain(std::iter::once(&(t.windows.len(), t.windows.len())))
        .enumerate()
    {
        let end = *a;
        if end > start {
            s.push_str(&format!(
                r#"<rect x="{:.1}" y="10" width="{:.1}" height="40" fill="{}"/>"#,
                x(start as f64),
                x(end as f64) - x(start as f64),
                colors[i % colors.len()]
            ));
        }
        start = (*b + 1).max(end);
    }
    for b in &t.boundaries {
        let (a, z) = (
            b.first_window.min(b.last_window),
            b.first_window.max(b.last_window),
        );
        let xm = (x(a as f64) + x(z as f64 + 1.0)) / 2.0;
        let dash = if b.gradual {
            r#" stroke-dasharray="4 3""#
        } else {
            ""
        };
        s.push_str(&format!(
            r##"<line x1="{xm:.1}" x2="{xm:.1}" y1="4" y2="56" stroke="#3b2a1a" stroke-width="2"{dash}/><text x="{xm:.1}" y="68" font-size="10" text-anchor="middle">{}</text>"##,
            esc(&b.id)
        ));
    }
    for f in &t.fossils {
        let xm = x(f.window as f64 + 0.5);
        s.push_str(&format!(
            r##"<circle cx="{xm:.1}" cy="30" r="3" fill="#1d4e89"/>"##
        ));
    }
    s.push_str("</svg>");
    s
}

/// Self-contained HTML (inline CSS only; a CSP meta tag forbids scripts and remote loads).
pub fn html(r: &EraReport) -> String {
    let mut h = String::new();
    h.push_str(r#"<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>StrataDB era report</title>
<style>
body{font:14px/1.45 -apple-system,system-ui,sans-serif;margin:24px auto;max-width:1000px;padding:0 16px;color:#222;background:#fbfaf7}
h1{font-size:22px;margin:0 0 4px}h2{font-size:17px;margin:28px 0 6px;border-bottom:1px solid #ddd;padding-bottom:4px}
table{border-collapse:collapse;width:100%;margin:8px 0}td,th{border-bottom:1px solid #eee;padding:4px 6px;text-align:left;vertical-align:top;font-size:13px}
.tag{display:inline-block;font-size:11px;padding:1px 6px;border-radius:4px;background:#eee;margin-right:4px}
.inf{background:#fff1d6;color:#7a4b00}.obs{background:#ddf3e4;color:#1d6b3a}.muted{color:#777}.mono{font-family:ui-monospace,monospace;font-size:12px}
</style></head><body>"#);
    h.push_str(&format!(
        "<h1>Era report</h1><div class=muted>{} · generated {} · StrataDB {} · sensitivity {:?}, k={}, q={}, min effect {}</div>",
        esc(&r.source),
        esc(&r.generated_at),
        esc(&r.tool_version),
        r.options.params.sensitivity,
        r.options.params.k,
        r.options.params.q,
        r.options.params.min_effect
    ));
    h.push_str("<ul>");
    for c in &r.caveats {
        h.push_str(&format!("<li class=muted>{}</li>", esc(c)));
    }
    h.push_str("</ul>");
    if !r.faults.is_empty() {
        h.push_str("<h2>Cross-table faults</h2><table><tr><th>Status</th><th>Interval</th><th>Tables</th><th>Chance</th></tr>");
        for f in &r.faults {
            h.push_str(&format!(
                "<tr><td><span class='tag inf'>INFERRED</span>{}</td><td class=mono>{} → {}</td><td>{}</td><td>{:.3}</td></tr>",
                if f.is_fault { "fault" } else { "weak co-occurrence" },
                esc(&f.lo_label),
                esc(&f.hi_label),
                esc(&f.tables.join(", ")),
                f.chance
            ));
        }
        h.push_str("</table>");
    }
    for t in &r.tables {
        h.push_str(&format!("<h2>{}</h2>", esc(&t.table)));
        if let Some(reason) = &t.skipped {
            h.push_str(&format!("<p class=muted>Skipped: {}</p>", esc(reason)));
            continue;
        }
        if let Some(a) = &t.axis {
            h.push_str(&format!(
                "<p><span class='tag {}'>{}</span>axis <b>{}</b> ({:?}): {}</p>",
                if a.user_selected { "obs" } else { "inf" },
                if a.user_selected {
                    "OBSERVED"
                } else {
                    "INFERRED"
                },
                esc(&a.column),
                a.kind,
                esc(&a.reasons.join("; "))
            ));
        }
        h.push_str(&format!(
            "<p class=muted>{} windows, {} sampled rows{}</p>",
            t.windows.len(),
            t.sampled_rows,
            if t.plan_from_stats {
                ", windows from pg_stats histogram (as fresh as the last ANALYZE)"
            } else {
                ""
            }
        ));
        h.push_str(&strata_svg(t));
        if t.boundaries.is_empty() {
            h.push_str("<p>No boundary found at this sensitivity. (Absence of a boundary is not proof that nothing changed.)</p>");
        }
        for b in &t.boundaries {
            h.push_str(&format!(
                "<h3>{} <span class='tag inf'>INFERRED</span><span class=tag>{:?} {:.2}</span>{}{}</h3><p class=mono>{} → {}</p><table><tr><th>Column</th><th>Signal</th><th>What changed</th><th>Effect (PSI)</th><th>q</th></tr>",
                esc(&b.id),
                b.band,
                b.confidence,
                if b.gradual { "<span class=tag>gradual</span>" } else { "" },
                if b.refined { format!("<span class=tag>refined ({} probes)</span>", b.refine_queries) } else { String::new() },
                esc(&b.lo_label),
                esc(&b.hi_label)
            ));
            for c in &b.changes {
                h.push_str(&format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{:.2}</td><td>{}</td></tr>",
                    esc(&c.column),
                    esc(c.feature.describe()),
                    esc(&c.note),
                    c.effect,
                    if c.q_adj < 1e-300 {
                        "&lt;1e-300".to_owned()
                    } else {
                        format!("{:.1e}", c.q_adj)
                    }
                ));
            }
            h.push_str("</table>");
        }
        if !t.fossils.is_empty() {
            h.push_str("<p><b>Fossils</b> (single windows unlike their neighbours):</p><ul>");
            for f in &t.fossils {
                h.push_str(&format!(
                    "<li class=mono>{} → {}: {}</li>",
                    esc(&f.lo_label),
                    esc(&f.hi_label),
                    esc(&f.columns.join(", "))
                ));
            }
            h.push_str("</ul>");
        }
        for n in &t.notes {
            h.push_str(&format!("<p class=muted>{}</p>", esc(n)));
        }
    }
    h.push_str("</body></html>\n");
    h
}
