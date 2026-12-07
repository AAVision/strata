import { useEffect, useState } from "react";
import { Check, ChevronDown, Download, Eye, Link2, Loader2, Square, Wrench } from "lucide-react";
import { Button } from "@/components/ui/button";
import { errorMessage } from "@/lib/api";
import type { Location } from "@/lib/migrateApi";
import { fmt, locId, locLabel } from "@/lib/migrateWords";
import { spiderApi, type CopyReport, type Level, type SpiderPhase, type SpiderProgress, type SpiderReport } from "@/lib/spiderApi";
import { c, copySentence, LEVEL, sharePct, LEVEL_ORDER, LINKED, LINKED_ORDER, nonBlank, originalVariants, rows, totals } from "@/lib/spiderWords";
import { clock } from "@/lib/scanProgress";
import { cn } from "@/lib/utils";

const PHASES: { p: SpiderPhase; title: string; what: string }[] = [
  { p: "original", title: "Read the original", what: "Counting its values and how many are written in several ways." },
  { p: "json", title: "Open JSON", what: "Listing the keys inside JSON columns that hold text." },
  { p: "sample", title: "Sample every place", what: "Checking the first 2,000 rows of every candidate column for shared values." },
  { p: "exact", title: "Read every row", what: "Each place that shares values is read in full and every value is compared exactly." },
  { p: "linked", title: "Compare own rows", what: "Copies that belong to a row of the original are compared with that row's value." },
];

/** Live progress while the spider runs. */
export function SpiderRunning({ progress, startedAt, onCancel }: { progress: SpiderProgress | null; startedAt: number; onCancel: () => void }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 500);
    return () => window.clearInterval(t);
  }, []);
  const at = PHASES.findIndex((x) => x.p === (progress?.phase === "linked" ? "exact" : progress?.phase ?? "original"));
  const ph = PHASES[Math.max(0, at)]!;
  const pct = progress && progress.total > 0 ? Math.round((progress.done / progress.total) * 100) : null;
  return (
    <div className="mx-auto mt-4 max-w-2xl space-y-4">
      <div className="flex items-center gap-3">
        <div className="min-w-0 flex-1">
          <div className="font-medium">The spider is walking the database</div>
          <div className="text-[11px] text-muted-foreground">Read-only. Copies found so far: {progress?.found ?? 0}</div>
        </div>
        <span className="tabular-nums text-xs text-muted-foreground">{clock((now - startedAt) / 1000)}</span>
        <Button size="sm" variant="outline" onClick={onCancel}>
          <Square /> Cancel
        </Button>
      </div>
      <ol className="space-y-1.5">
        {PHASES.map((x, i) => {
          const state = i < at ? "done" : i === at ? "now" : "next";
          return (
            <li key={x.p} className={cn("flex items-center gap-2 rounded-md border px-3 py-2 text-xs", state === "now" ? "border-accent bg-accent/5" : "border-border")}>
              <span className={cn("flex size-5 items-center justify-center rounded-full text-[10px]", state === "done" ? "bg-ok/15 text-ok" : state === "now" ? "bg-accent text-background" : "bg-muted text-muted-foreground")}>
                {state === "done" ? <Check className="size-3" /> : state === "now" ? <Loader2 className="size-3 animate-spin" /> : i + 1}
              </span>
              <span className={cn("font-medium", state === "next" && "text-muted-foreground")}>{x.title}</span>
              {state === "now" && <span className="min-w-0 flex-1 truncate text-muted-foreground">{x.what}</span>}
            </li>
          );
        })}
      </ol>
      <div className="space-y-1 text-xs">
        <div className="flex gap-2 text-muted-foreground">
          <span className="min-w-0 flex-1 truncate">
            {ph.title}: <span className="font-mono text-foreground">{progress?.what || "…"}</span>
          </span>
          {progress && progress.total > 0 && (
            <span className="tabular-nums">
              {fmt(progress.done)} / {fmt(progress.total)}
            </span>
          )}
        </div>
        <div className="h-2 overflow-hidden rounded-full bg-muted">
          <div className="h-full rounded-full bg-accent transition-[width]" style={{ width: `${pct ?? 3}%` }} />
        </div>
      </div>
    </div>
  );
}

function Bar({ r }: { r: CopyReport }) {
  const total = Math.max(1, rows(r));
  return (
    <div className="flex h-2.5 w-full overflow-hidden rounded-full bg-muted">
      {LEVEL_ORDER.map((l) => (c(r, l) > 0 ? <div key={l} className={LEVEL[l].bar} style={{ width: `${(c(r, l) / total) * 100}%` }} title={`${LEVEL[l].label}: ${fmt(c(r, l))}`} /> : null))}
    </div>
  );
}

function Pairs({ sessionId, original, copy, level, linked, timeout }: { sessionId: string; original: Location; copy: Location; level?: Level; linked?: string; timeout: number }) {
  const [rows, setRows] = useState<[string, string | null][] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    spiderApi
      .samples(sessionId, { original, copy, level, linked, timeout_secs: timeout })
      .then((r) => alive && setRows(r))
      .catch((e) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [sessionId, original, copy, level, linked, timeout]);
  if (error) return <div className="text-bad">{error}</div>;
  if (!rows) return <Loader2 className="size-3.5 animate-spin" />;
  if (rows.length === 0) return <div className="text-muted-foreground">No examples.</div>;
  return (
    <table className="w-full font-mono text-[11px]">
      <thead className="text-[10px] text-muted-foreground">
        <tr>
          <th className="text-left font-normal">here</th>
          <th />
          <th className="text-left font-normal">{linked ? "its own row in the original" : "the original's value"}</th>
        </tr>
      </thead>
      <tbody>
        {rows.map(([a, b], i) => (
          <tr key={i} className="border-t border-border/40">
            <td className="py-0.5 pr-2 [overflow-wrap:anywhere]">{JSON.stringify(a)}</td>
            <td className="w-5 text-muted-foreground">→</td>
            <td className="py-0.5 [overflow-wrap:anywhere]">{b === null ? <span className="text-muted-foreground">none</span> : JSON.stringify(b)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function CopyRow({ sessionId, report, r, timeout }: { sessionId: string; report: SpiderReport; r: CopyReport; timeout: number }) {
  const [open, setOpen] = useState(false);
  const [peek, setPeek] = useState<string | null>(null);
  const nb = nonBlank(r);
  return (
    <div className="rounded-lg border border-border bg-card">
      <button className="flex w-full items-center gap-3 px-3 py-2 text-left text-xs" onClick={() => setOpen(!open)}>
        <span className="w-72 shrink-0">
          <span className="block font-mono [overflow-wrap:anywhere]">{locLabel(r.location)}</span>
          <span className="block text-[10px] text-muted-foreground">
            {r.kind === "copy" ? "copy" : r.kind === "partial" ? "partial copy" : "few values in common"}
            {r.linked && (
              <>
                {" · "}
                <Link2 className="inline size-3" /> linked {r.linked.fk_column ? `by ${r.linked.fk_column}` : "(same row)"}
              </>
            )}
          </span>
        </span>
        <span className="min-w-0 flex-1 space-y-1">
          <Bar r={r} />
          <span className="block truncate text-[11px] text-muted-foreground">{copySentence(r)}</span>
        </span>
        <span className="w-24 shrink-0 text-right tabular-nums text-muted-foreground">{fmt(rows(r))} rows</span>
        <ChevronDown className={cn("size-4 shrink-0 text-muted-foreground transition-transform", open && "rotate-180")} />
      </button>
      {open && (
        <div className="grid gap-4 border-t border-border px-3 py-3 text-xs md:grid-cols-2">
          <div>
            <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">Every value, compared with all of the original's values</div>
            {LEVEL_ORDER.filter((l) => c(r, l) > 0).map((l) => (
              <div key={l}>
                <div className="flex items-center gap-2 py-0.5">
                  <span className={cn("size-2 shrink-0 rounded-full", LEVEL[l].bar)} />
                  <span className="w-48 font-medium" title={LEVEL[l].hint}>
                    {LEVEL[l].label}
                  </span>
                  <span className="w-20 text-right tabular-nums">{fmt(c(r, l))}</span>
                  <span className="w-12 text-right tabular-nums text-muted-foreground">{nb && l !== "empty" && l !== "null" ? sharePct(c(r, l), nb) : ""}</span>
                  {l !== "null" && l !== "empty" && (
                    <button className="ml-auto inline-flex items-center gap-1 text-[11px] text-accent hover:underline" onClick={() => setPeek(peek === `l:${l}` ? null : `l:${l}`)}>
                      <Eye className="size-3" /> {peek === `l:${l}` ? "hide" : "examples"}
                    </button>
                  )}
                </div>
                {peek === `l:${l}` && (
                  <div className="my-1 rounded-md bg-muted/40 p-2">
                    <Pairs sessionId={sessionId} original={report.original} copy={r.location} level={l} timeout={timeout} />
                  </div>
                )}
              </div>
            ))}
          </div>
          <div>
            <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">Compared with its own row</div>
            {!r.linked ? (
              <p className="text-muted-foreground">
                This table has no foreign key to {report.original.table}, so its rows cannot be paired with original rows. Linking it is one of the
                fixes in the next step.
              </p>
            ) : (
              <>
                <p className="mb-1 text-muted-foreground">Through {r.linked.via}.</p>
                {LINKED_ORDER.filter((k) => (r.linked?.counts[k] ?? 0) > 0).map((k) => {
                  const L = LINKED[k] ?? { label: k, tone: "muted" as const };
                  return (
                    <div key={k}>
                      <div className="flex items-center gap-2 py-0.5">
                        <span className={cn("w-60", L.tone === "bad" && "font-medium text-bad", L.tone === "ok" && "text-ok", L.tone === "warn" && "text-warn", L.tone === "muted" && "text-muted-foreground")}>{L.label}</span>
                        <span className="w-20 text-right tabular-nums">{fmt(r.linked?.counts[k])}</span>
                        {k !== "same" && k !== "copy_empty" && (
                          <button className="ml-auto inline-flex items-center gap-1 text-[11px] text-accent hover:underline" onClick={() => setPeek(peek === `k:${k}` ? null : `k:${k}`)}>
                            <Eye className="size-3" /> {peek === `k:${k}` ? "hide" : "examples"}
                          </button>
                        )}
                      </div>
                      {peek === `k:${k}` && (
                        <div className="my-1 rounded-md bg-muted/40 p-2">
                          <Pairs sessionId={sessionId} original={report.original} copy={r.location} linked={k} timeout={timeout} />
                        </div>
                      )}
                    </div>
                  );
                })}
              </>
            )}
            <p className="mt-2 text-[10px] text-muted-foreground">Read in full in {(r.elapsed_ms / 1000).toFixed(1)} s. Examples are fetched live and never saved.</p>
          </div>
        </div>
      )}
    </div>
  );
}

/** Step 3: the analysis. */
export function AnalysisStep({ sessionId, report, timeout, onFix }: { sessionId: string; report: SpiderReport; timeout: number; onFix: () => void }) {
  const t = totals(report);
  const real = report.copies.filter((x) => x.kind !== "weak");
  const weak = report.copies.filter((x) => x.kind === "weak");
  const [showWeak, setShowWeak] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const p = report.profile;
  return (
    <div className="mx-auto max-w-5xl space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <div className="min-w-0 flex-1">
          <div className="font-medium">
            Where the values of <span className="font-mono">{locLabel(report.original)}</span> live
          </div>
          <div className="text-[11px] text-muted-foreground">
            {fmt(report.candidates)} places in {fmt(report.tables)} tables sampled, {fmt(report.exact_scans)} read in full · {clock(report.elapsed_ms / 1000)} ·{" "}
            {report.started_at}
          </div>
        </div>
        <Button
          size="sm"
          variant="outline"
          onClick={() => {
            setErr(null);
            spiderApi.saveReport(report).then(setSaved).catch((e) => setErr(errorMessage(e)));
          }}
        >
          <Download /> Export report
        </Button>
        <Button size="sm" onClick={onFix} disabled={real.length === 0}>
          <Wrench /> Plan the fix
        </Button>
      </div>
      {saved && (
        <div className="rounded-md border border-ok/30 bg-ok/5 px-3 py-2 text-xs text-ok">
          Saved to <span className="font-mono">{saved}</span> (counts only, no values).
        </div>
      )}
      {err && <div className="rounded-md border border-bad/30 bg-bad/5 px-3 py-2 text-xs text-bad">{err}</div>}

      <div className="grid grid-cols-2 gap-2 md:grid-cols-4">
        {[
          { label: "Places with copies", v: t.places, sub: `in ${t.tables} tables`, cls: "" },
          { label: "Written differently", v: t.differently, sub: "spaces, case or format", cls: t.differently ? "text-warn" : "text-ok" },
          { label: "Not in the original", v: t.missing, sub: "values nobody else has", cls: t.missing ? "text-bad" : "text-ok" },
          { label: "Stale copies", v: t.stale, sub: "disagree with their own row", cls: t.stale ? "text-bad" : "text-ok" },
        ].map((x) => (
          <div key={x.label} className="rounded-lg border border-border bg-card px-3 py-2">
            <div className="text-[11px] text-muted-foreground">{x.label}</div>
            <div className={cn("text-xl font-semibold tabular-nums", x.cls)}>{fmt(x.v)}</div>
            <div className="text-[10px] text-muted-foreground">{x.sub}</div>
          </div>
        ))}
      </div>

      {p && (
        <div className="rounded-lg border border-border bg-card p-3 text-xs">
          <div className="mb-1 font-medium">The original itself</div>
          <p className="text-muted-foreground">
            {fmt(p.rows)} rows, {fmt(p.distinct)} different values{p.nulls + p.blanks ? `, ${fmt(p.nulls + p.blanks)} empty` : ""}.{" "}
            {originalVariants(p) > 0 ? (
              <span className="text-warn">
                {fmt(originalVariants(p))} of its values are the same as another value once spaces ({fmt(p.distinct - p.distinct_spaces)}), case (
                {fmt(p.distinct_spaces - p.distinct_case)}) or format ({fmt(p.distinct_case - p.distinct_format)}) are ignored. The original is inconsistent too.
              </span>
            ) : (
              <span className="text-ok">Every value is written one way only.</span>
            )}
          </p>
        </div>
      )}

      <div className="flex flex-wrap gap-3 text-[11px] text-muted-foreground">
        {LEVEL_ORDER.map((l) => (
          <span key={l} className="inline-flex items-center gap-1" title={LEVEL[l].hint}>
            <span className={cn("size-2.5 rounded-sm", LEVEL[l].bar)} /> {LEVEL[l].label}
          </span>
        ))}
      </div>

      {real.length === 0 ? (
        <p className="rounded-lg border border-dashed border-border p-6 text-center text-muted-foreground">No other place holds these values.</p>
      ) : (
        <div className="space-y-1.5">
          {real.map((r) => (
            <CopyRow key={locId(r.location)} sessionId={sessionId} report={report} r={r} timeout={timeout} />
          ))}
        </div>
      )}

      {weak.length > 0 && (
        <div>
          <button className="text-xs text-muted-foreground hover:text-foreground" onClick={() => setShowWeak(!showWeak)}>
            {showWeak ? "Hide" : "Show"} {weak.length} place(s) that share only a few values (probably unrelated)
          </button>
          {showWeak && (
            <div className="mt-1.5 space-y-1.5">
              {weak.map((r) => (
                <CopyRow key={locId(r.location)} sessionId={sessionId} report={report} r={r} timeout={timeout} />
              ))}
            </div>
          )}
        </div>
      )}

      {report.notes.length > 0 && (
        <details className="text-[11px] text-muted-foreground">
          <summary className="cursor-pointer">{report.notes.length} note(s)</summary>
          <ul className="mt-1 space-y-0.5">
            {report.notes.map((n) => (
              <li key={n}>· {n}</li>
            ))}
          </ul>
        </details>
      )}
      <p className="text-[11px] text-muted-foreground">
        Every number above comes from reading every row of each place. “Written differently” means the same value once extra spaces and invisible
        characters are removed, upper/lower case is ignored, or only letters and digits are kept. These are the values a fix can make agree.
      </p>
    </div>
  );
}
