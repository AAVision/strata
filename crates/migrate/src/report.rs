//! Self-contained HTML report of a spider run. Holds counts and names only,
//! never row values.

use std::fmt::Write as _;

use crate::rules::Level;
use crate::spider::{CopyKind, CopyReport, SpiderReport};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn n(x: i64) -> String {
    let s = x.abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if x < 0 { format!("-{out}") } else { out }
}

fn pct(a: i64, b: i64) -> String {
    if b <= 0 {
        "–".into()
    } else {
        format!("{:.1}%", a as f64 * 100.0 / b as f64)
    }
}

const COLORS: [(Level, &str, &str); 7] = [
    (Level::Exact, "#2f855a", "identical"),
    (Level::Spaces, "#b7791f", "spaces only"),
    (Level::Case, "#dd6b20", "upper/lower case only"),
    (Level::Format, "#c05621", "format only"),
    (Level::Missing, "#c53030", "not in the original"),
    (Level::Empty, "#a0aec0", "blank"),
    (Level::Null, "#e2e8f0", "no value"),
];

fn bar(c: &CopyReport) -> String {
    let total: i64 = COLORS.iter().map(|(l, _, _)| c.count(*l)).sum();
    let mut s = String::from("<div class=bar>");
    for (l, col, label) in COLORS {
        let v = c.count(l);
        if v > 0 && total > 0 {
            let _ = write!(
                s,
                "<span style=\"width:{:.3}%;background:{col}\" title=\"{label}: {}\"></span>",
                v as f64 * 100.0 / total as f64,
                n(v)
            );
        }
    }
    s.push_str("</div>");
    s
}

pub fn html(r: &SpiderReport) -> String {
    let real: Vec<&CopyReport> = r
        .copies
        .iter()
        .filter(|c| c.kind != CopyKind::Weak)
        .collect();
    let differ: i64 = real
        .iter()
        .map(|c| c.count(Level::Spaces) + c.count(Level::Case) + c.count(Level::Format))
        .sum();
    let missing: i64 = real.iter().map(|c| c.count(Level::Missing)).sum();
    let stale: i64 = real
        .iter()
        .filter_map(|c| c.linked.as_ref())
        .map(|l| l.counts.get("different").copied().unwrap_or(0))
        .sum();
    let tables = real
        .iter()
        .map(|c| (&c.location.schema, &c.location.table))
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let mut h = String::new();
    let _ = write!(
        h,
        "<!DOCTYPE html><html><head><meta charset=utf-8><title>Strata: copies of {o}</title><style>\
         body{{font:14px/1.5 system-ui,sans-serif;max-width:1100px;margin:32px auto;padding:0 20px;color:#1a202c}}\
         h1{{font-size:22px}}h2{{font-size:16px;margin-top:28px}}table{{border-collapse:collapse;width:100%}}\
         td,th{{border-bottom:1px solid #e2e8f0;padding:6px 8px;text-align:left;vertical-align:top}}th{{font-size:12px;color:#4a5568}}\
         .num{{text-align:right;font-variant-numeric:tabular-nums}}.cards{{display:flex;gap:10px;flex-wrap:wrap}}\
         .card{{border:1px solid #e2e8f0;border-radius:8px;padding:10px 14px;min-width:150px}}.card b{{display:block;font-size:22px}}\
         .bar{{display:flex;height:10px;border-radius:5px;overflow:hidden;background:#edf2f7;min-width:200px}}\
         .legend span{{display:inline-block;margin-right:12px;font-size:12px}}.legend i{{display:inline-block;width:10px;height:10px;border-radius:2px;margin-right:4px}}\
         .muted{{color:#718096;font-size:12px}}code{{font-size:12px}}</style></head><body>",
        o = esc(&crate::plan::friendly(&r.original))
    );
    let _ = write!(
        h,
        "<h1>Where the values of <code>{}</code> live</h1><p class=muted>Database {} · started {} · {:.0} s · Strata read every row of each place below (read-only). Counts only; no values are in this file.</p>",
        esc(&crate::plan::friendly(&r.original)),
        esc(&r.database),
        esc(&r.started_at),
        r.elapsed_ms as f64 / 1000.0
    );
    let _ = write!(
        h,
        "<div class=cards><div class=card>Places with copies<b>{}</b><span class=muted>in {} tables</span></div>\
         <div class=card>Values written differently<b>{}</b><span class=muted>spaces, case or format</span></div>\
         <div class=card>Values not in the original<b>{}</b></div><div class=card>Stale copies<b>{}</b><span class=muted>differ from their own row</span></div></div>",
        real.len(),
        tables,
        n(differ),
        n(missing),
        n(stale)
    );
    if let Some(p) = &r.profile {
        let _ = write!(
            h,
            "<h2>The original</h2><table><tr><th>Rows</th><th>No value</th><th>Blank</th><th>Different values</th><th>…if spaces are ignored</th><th>…and case</th><th>…and format</th></tr>\
             <tr><td class=num>{}</td><td class=num>{}</td><td class=num>{}</td><td class=num>{}</td><td class=num>{}</td><td class=num>{}</td><td class=num>{}</td></tr></table>\
             <p class=muted>If the numbers fall from left to right, the original itself holds the same value written in several ways ({} values collapse when case and format are ignored).</p>",
            n(p.rows),
            n(p.nulls),
            n(p.blanks),
            n(p.distinct),
            n(p.distinct_spaces),
            n(p.distinct_case),
            n(p.distinct_format),
            n(p.distinct - p.distinct_format)
        );
    }
    h.push_str("<h2>Copies</h2><p class=legend>");
    for (_, col, label) in COLORS {
        let _ = write!(h, "<span><i style=\"background:{col}\"></i>{label}</span>");
    }
    h.push_str("</p><table><tr><th>Place</th><th>Values compared with the original</th><th class=num>Rows</th><th class=num>Identical</th><th class=num>Written differently</th><th class=num>Not in original</th><th>Own row</th></tr>");
    for c in &r.copies {
        let rows: i64 = c.counts.values().sum();
        let linked = c.linked.as_ref().map_or("–".to_owned(), |l| {
            let g = |k: &str| l.counts.get(k).copied().unwrap_or(0);
            format!(
                "via {}: {} same, {} written differently, <b>{}</b> different",
                esc(&l.via),
                n(g("same")),
                n(g("spaces") + g("case") + g("format")),
                n(g("different"))
            )
        });
        let _ = write!(
            h,
            "<tr><td><code>{}</code><div class=muted>{}{}</div></td><td>{}</td><td class=num>{}</td><td class=num>{}</td><td class=num>{}</td><td class=num>{}</td><td class=muted>{linked}</td></tr>",
            esc(&crate::plan::friendly(&c.location)),
            match c.kind {
                CopyKind::Copy => "copy",
                CopyKind::Partial => "partial copy",
                CopyKind::Weak => "few values in common",
            },
            c.error
                .as_ref()
                .map(|e| format!(" · {}", esc(e)))
                .unwrap_or_default(),
            bar(c),
            n(rows),
            pct(c.count(Level::Exact), c.non_blank()),
            n(c.count(Level::Spaces) + c.count(Level::Case) + c.count(Level::Format)),
            n(c.count(Level::Missing))
        );
    }
    h.push_str("</table>");
    let _ = write!(
        h,
        "<h2>How this was measured</h2><p class=muted>{} candidate places in {} tables were sampled; {} were then read in full. Every value is compared with all of the original's values: identical, or the same after removing extra spaces and invisible characters, ignoring upper/lower case, or keeping only letters and digits. “Own row” compares each copy with the original value of the row it belongs to (by foreign key, or the same row).</p>",
        r.candidates, r.tables, r.exact_scans
    );
    if !r.notes.is_empty() {
        h.push_str("<h2>Notes</h2><ul>");
        for x in &r.notes {
            let _ = write!(h, "<li class=muted>{}</li>", esc(x));
        }
        h.push_str("</ul>");
    }
    h.push_str("</body></html>");
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Location;
    use crate::spider::{LinkedCompare, OriginalProfile};
    use std::collections::BTreeMap;

    #[test]
    fn renders_counts_and_escapes_names() {
        let loc = |t: &str, c: &str| Location {
            schema: "public".into(),
            table: t.into(),
            column: c.into(),
            json_path: vec![],
            data_type: "text".into(),
        };
        let mut counts = BTreeMap::new();
        counts.insert("exact".to_owned(), 900);
        counts.insert("case".to_owned(), 80);
        counts.insert("missing".to_owned(), 20);
        let mut lc = BTreeMap::new();
        lc.insert("different".to_owned(), 7);
        let r = SpiderReport {
            original: loc("users", "email"),
            database: "app<x>".into(),
            started_at: "now".into(),
            profile: Some(OriginalProfile {
                rows: 1000,
                nulls: 0,
                blanks: 0,
                distinct: 990,
                distinct_spaces: 990,
                distinct_case: 950,
                distinct_format: 950,
            }),
            copies: vec![CopyReport {
                location: loc("orders", "customer_email"),
                row_estimate: 1000.0,
                kind: CopyKind::Copy,
                counts,
                distinct: BTreeMap::new(),
                sample_hits: 10,
                linked: Some(LinkedCompare {
                    via: "orders.user_id → users.id".into(),
                    fk_column: Some("user_id".into()),
                    counts: lc,
                }),
                elapsed_ms: 5,
                error: None,
            }],
            candidates: 40,
            tables: 9,
            exact_scans: 1,
            notes: vec![],
            elapsed_ms: 1500,
        };
        let h = html(&r);
        assert!(h.contains("app&lt;x&gt;"));
        assert!(h.contains("orders.customer_email"));
        assert!(h.contains("90.0%"));
        assert!(h.contains("<b>7</b> different"));
        assert!(h.contains("1,000"));
    }
}
