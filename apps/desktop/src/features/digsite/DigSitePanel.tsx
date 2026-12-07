import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ChevronRight, Download, FlaskConical, History, Layers, Loader2, Play, Search, Square } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Segmented } from "@/components/ui/page";
import { errorMessage } from "@/lib/api";
import { erasApi, type Boundary, type EraReport, type EraReportMeta, type ScanProgress, type Sensitivity } from "@/lib/erasApi";
import type { Hit } from "@/lib/strata";
import { cn } from "@/lib/utils";
import { EvidencePanel } from "./EvidencePanel";
import { StrataCanvas } from "./StrataCanvas";

const SENS: { v: Sensitivity; label: string; hint: string }[] = [
  { v: "conservative", label: "Only clear changes", hint: "Recommended. Misses weak changes rather than inventing them (q 0.01, 4 windows each side, PSI ≥ 0.25)." },
  { v: "balanced", label: "Balanced", hint: "q 0.05, 3 windows each side, PSI ≥ 0.2." },
  { v: "sensitive", label: "Catch subtle changes", hint: "More changes found, and more false ones (q 0.1, 2 windows, PSI ≥ 0.1)." },
];

type Show = "changed" | "all" | "skipped";

interface Progress {
  table: string;
  tablesDone: number;
  tablesTotal: number;
  windows: string | null;
}

function Stat({ label, value, sub, tone }: { label: string; value: React.ReactNode; sub?: string; tone?: "warn" | "ok" }) {
  return (
    <div className="min-w-36 flex-1 rounded-lg border border-border bg-card px-3 py-2">
      <div className="text-[11px] text-muted-foreground">{label}</div>
      <div className={cn("text-xl font-semibold tabular-nums", tone === "warn" && "text-warn", tone === "ok" && "text-ok")}>{value}</div>
      {sub && <div className="truncate text-[10px] text-muted-foreground">{sub}</div>}
    </div>
  );
}

/**
 * The Dig Site: one stratum row per table on a shared time axis. Only real
 * scan results are drawn; with no scan there is nothing to show.
 * `sessionId` null = demo mode (synthetic in-memory data, no database).
 */
export function DigSitePanel({ sessionId }: { sessionId: string | null }) {
  const [sens, setSens] = useState<Sensitivity>("conservative");
  const [report, setReport] = useState<EraReport | null>(null);
  const [running, setRunning] = useState<string | null>(null);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<Hit | null>(null);
  const [history, setHistory] = useState<EraReportMeta[]>([]);
  const [show, setShow] = useState<Show>("changed");
  const [query, setQuery] = useState("");
  const runningRef = useRef<string | null>(null);
  const progressRef = useRef<Progress | null>(null);

  // Progress arrives once per window of every table: keep it in a ref and
  // render at most 5 times a second (re-rendering per event made scans lag).
  useEffect(() => {
    let un: (() => void) | undefined;
    let alive = true;
    const tick = window.setInterval(() => {
      if (runningRef.current) setProgress(progressRef.current ? { ...progressRef.current } : null);
    }, 200);
    erasApi
      .onProgress((p: ScanProgress) => {
        if (p.scan_id !== runningRef.current) return;
        const cur = progressRef.current ?? { table: "", tablesDone: 0, tablesTotal: 0, windows: null };
        if (p.type === "table_started") progressRef.current = { ...cur, table: p.table, tablesTotal: p.total, windows: null };
        else if (p.type === "windows") progressRef.current = { ...cur, table: p.table, windows: `${p.done}/${p.total} windows` };
        else progressRef.current = { ...cur, tablesDone: cur.tablesDone + 1 };
      })
      .then((f) => {
        if (alive) un = f;
        else f();
      })
      .catch(() => undefined);
    return () => {
      alive = false;
      window.clearInterval(tick);
      un?.();
    };
  }, []);

  useEffect(() => {
    if (!sessionId) return;
    let alive = true;
    erasApi
      .reports(sessionId)
      .then((h) => alive && setHistory(h))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [sessionId, report]);

  const show_ = useCallback((r: EraReport) => {
    setReport(r);
    setSelected(null);
    setShow(r.tables.some((t) => t.boundaries.length > 0) ? "changed" : "all");
  }, []);

  async function run() {
    setError(null);
    const id = `scan-${Date.now()}`;
    runningRef.current = id;
    progressRef.current = null;
    setRunning(id);
    setProgress(null);
    try {
      show_(sessionId ? await erasApi.scan({ session_id: sessionId, scan_id: id, tables: [], sensitivity: sens }) : await erasApi.demo(sens));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      runningRef.current = null;
      setRunning(null);
    }
  }

  async function exportHtml() {
    if (!report) return;
    try {
      // Saved by the backend (Downloads folder); the notification shows the path.
      await erasApi.save(report);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  const stats = useMemo(() => {
    if (!report) return null;
    const scanned = report.tables.filter((t) => !t.skipped);
    const changed = report.tables.filter((t) => t.boundaries.length > 0);
    const all: { t: string; b: Boundary }[] = report.tables.flatMap((t) => t.boundaries.map((b) => ({ t: t.table, b })));
    const biggest = [...all].sort((a, b) => b.b.confidence - a.b.confidence || b.b.changes.length - a.b.changes.length).slice(0, 6);
    return {
      scanned: scanned.length,
      skipped: report.tables.length - scanned.length,
      changed: changed.length,
      boundaries: all.length,
      faults: report.faults.filter((f) => f.is_fault).length,
      biggest,
    };
  }, [report]);

  // What the canvas draws: filtered by the chips and the search box.
  const view = useMemo(() => {
    if (!report) return null;
    const q = query.trim().toLowerCase();
    const tables = report.tables.filter((t) => {
      if (q && !t.table.toLowerCase().includes(q)) return false;
      if (show === "changed") return t.boundaries.length > 0;
      if (show === "skipped") return t.skipped !== null;
      return true;
    });
    return { ...report, tables };
  }, [report, show, query]);

  const demo = sessionId === null;
  const pct = progress && progress.tablesTotal > 0 ? Math.round((progress.tablesDone / progress.tablesTotal) * 100) : null;

  return (
    <div className="flex h-full min-h-0 flex-col">
      {/* Toolbar: what, how strict, go. */}
      <div className="flex flex-wrap items-center gap-3 border-b border-border px-4 py-2.5">
        <div className="flex items-center gap-2">
          <Layers className="size-4 text-accent" />
          <div>
            <div className="font-medium leading-tight">Dig Site</div>
            <div className="text-[11px] text-muted-foreground">When did the shape of your data change?</div>
          </div>
          {demo && (
            <Badge tone="warn" title="Rows come from the fixture generator in memory; no database is read">
              synthetic demo
            </Badge>
          )}
        </div>
        <label className="flex items-center gap-2 text-xs">
          <span className="text-muted-foreground">Report</span>
          <select
            className="h-8 rounded-md border border-border bg-card px-2 text-xs"
            value={sens}
            onChange={(e) => setSens(e.target.value as Sensitivity)}
            title={SENS.find((s) => s.v === sens)?.hint}
          >
            {SENS.map((s) => (
              <option key={s.v} value={s.v} title={s.hint}>
                {s.label}
              </option>
            ))}
          </select>
        </label>
        {running ? (
          <Button size="sm" variant="outline" onClick={() => void erasApi.cancel(running)} disabled={demo}>
            <Square /> Cancel
          </Button>
        ) : (
          <Button size="sm" onClick={() => void run()}>
            {demo ? <FlaskConical /> : <Play />} {report ? "Scan again" : demo ? "Run demo scan" : "Scan all tables"}
          </Button>
        )}
        <div className="flex-1" />
        {!demo && history.length > 0 && (
          <label className="inline-flex items-center gap-1 text-xs text-muted-foreground" title="Open an earlier scan">
            <History className="size-3.5" />
            <select
              className="h-8 rounded-md border border-border bg-card px-1.5 text-xs"
              value=""
              onChange={async (e) => {
                if (!e.target.value) return;
                try {
                  show_(await erasApi.report(e.target.value));
                } catch (err) {
                  setError(errorMessage(err));
                }
              }}
            >
              <option value="">Earlier scans…</option>
              {history.map((h) => (
                <option key={h.id} value={h.id}>
                  {new Date(h.created_at * 1000).toLocaleString()} · {h.boundaries} change(s)
                </option>
              ))}
            </select>
          </label>
        )}
        {report && (
          <Button size="sm" variant="outline" onClick={() => void exportHtml()} title="Save a self-contained HTML report (no row values) to your Downloads folder">
            <Download /> Export
          </Button>
        )}
      </div>

      {running && (
        <div className="border-b border-border px-4 py-2 text-xs">
          <div className="mb-1 flex items-center gap-2 text-muted-foreground">
            <Loader2 className="size-3.5 animate-spin" />
            {progress?.table ? (
              <span>
                {progress.tablesDone}/{progress.tablesTotal} tables · now <span className="font-mono text-foreground">{progress.table}</span>
                {progress.windows && ` (${progress.windows})`}
              </span>
            ) : (
              <span>{demo ? "Generating and scanning synthetic tables…" : "Reading the catalog…"}</span>
            )}
            {pct !== null && <span className="ml-auto tabular-nums">{pct}%</span>}
          </div>
          <div className="h-1 overflow-hidden rounded bg-muted">
            <div className={cn("h-full bg-accent transition-[width] duration-200", pct === null && "w-1/3 animate-pulse")} style={pct !== null ? { width: `${pct}%` } : undefined} />
          </div>
        </div>
      )}

      {error && <div className="border-b border-bad/30 bg-bad/5 px-4 py-2 text-xs text-bad">{error}</div>}

      <div className="flex min-h-0 flex-1">
        <div className="min-w-0 flex-1 overflow-auto p-4">
          {!report && !running && (
            <div className="mx-auto mt-10 max-w-lg text-center">
              <div className="mx-auto mb-4 flex h-28 w-16 flex-col overflow-hidden rounded-md border border-dashed border-border">
                {[0, 1, 2, 3, 4, 5].map((i) => (
                  <div key={i} className="flex-1 border-b border-dashed border-border last:border-b-0" />
                ))}
              </div>
              <div className="mb-1 font-medium">No scan yet</div>
              <p className="text-muted-foreground">
                {demo
                  ? "The demo generates synthetic tables in memory and runs the same engine on them. No database is touched."
                  : "A scan samples each table along its creation-time column (read-only, a few batched queries per table) and shows where the data's conventions changed: a new status value, a column that started being filled, a format switch."}
              </p>
              <Button className="mt-4" onClick={() => void run()}>
                {demo ? <FlaskConical /> : <Play />} {demo ? "Run demo scan" : "Scan all tables"}
              </Button>
            </div>
          )}

          {report && stats && view && (
            <div className="space-y-4">
              <div className="flex flex-wrap gap-2">
                <Stat label="Tables scanned" value={stats.scanned} sub={stats.skipped ? `${stats.skipped} skipped (no usable time column)` : report.source} />
                <Stat label="Tables that changed" value={stats.changed} tone={stats.changed ? "warn" : "ok"} />
                <Stat label="Change points" value={stats.boundaries} sub={`report: ${SENS.find((s) => s.v === report.options.params.sensitivity)?.label.toLowerCase() ?? report.options.params.sensitivity}`} />
                <Stat label="Changes across tables" value={stats.faults} sub="at the same time in several tables" tone={stats.faults ? "warn" : undefined} />
              </div>

              {stats.biggest.length > 0 && (
                <div className="rounded-lg border border-border bg-card p-3">
                  <div className="mb-2 text-xs font-semibold">Biggest changes</div>
                  <ul className="grid gap-1 md:grid-cols-2">
                    {stats.biggest.map(({ t, b }) => (
                      <li key={`${t}-${b.id}`}>
                        <button
                          className={cn(
                            "flex w-full items-center gap-2 rounded px-2 py-1 text-left text-xs hover:bg-muted",
                            selected?.kind === "boundary" && selected.table === t && selected.id === b.id && "bg-accent/12",
                          )}
                          onClick={() => setSelected({ kind: "boundary", table: t, id: b.id })}
                        >
                          <span className="font-mono font-medium">{t.split(".").pop()}</span>
                          <span className="text-muted-foreground">{b.lo_label.slice(0, 10)}</span>
                          <span className="min-w-0 flex-1 truncate">{b.columns.slice(0, 3).join(", ")}</span>
                          <Badge tone={b.band === "high" ? "ok" : b.band === "medium" ? "neutral" : "warn"}>{b.band}</Badge>
                          <ChevronRight className="size-3 text-muted-foreground" />
                        </button>
                      </li>
                    ))}
                  </ul>
                </div>
              )}

              <div className="flex flex-wrap items-center gap-2">
                <Segmented<Show>
                  value={show}
                  onChange={setShow}
                  size="xs"
                  options={[
                    { value: "changed", label: `Changed (${stats.changed})` },
                    { value: "all", label: `All (${report.tables.length})` },
                    { value: "skipped", label: `Skipped (${stats.skipped})` },
                  ]}
                />
                <div className="relative w-56">
                  <Search className="pointer-events-none absolute left-2.5 top-2 size-3.5 text-muted-foreground" />
                  <Input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Find a table" className="h-7 pl-8 text-xs" spellCheck={false} />
                </div>
                <div className="ml-auto flex flex-wrap items-center gap-3 text-[11px] text-muted-foreground">
                  <span className="inline-flex items-center gap-1">
                    <span className="inline-block h-3 w-px bg-foreground" /> sudden change
                  </span>
                  <span className="inline-flex items-center gap-1">
                    <span className="inline-block h-3 w-0 border-l border-dashed border-foreground" /> gradual
                  </span>
                  <span className="inline-flex items-center gap-1">
                    <span className="inline-block size-2 rounded-full bg-observed" /> one-off oddity
                  </span>
                  <span className="inline-flex items-center gap-1">
                    <span className="inline-block h-2.5 w-3 bg-inferred/40" /> across tables
                  </span>
                </div>
              </div>

              {view.tables.length === 0 ? (
                <p className="rounded-lg border border-dashed border-border p-6 text-center text-muted-foreground">
                  {show === "changed" && !query ? "No table changed at this setting. Try “Catch subtle changes”, or show all tables." : "No table matches."}
                </p>
              ) : (
                <StrataCanvas report={view} selected={selected} onSelect={setSelected} />
              )}

              <details className="text-[11px] text-muted-foreground">
                <summary className="cursor-pointer">About this scan</summary>
                <ul className="mt-1 space-y-0.5">
                  {report.caveats.map((c) => (
                    <li key={c}>· {c}</li>
                  ))}
                </ul>
              </details>
            </div>
          )}
        </div>
        {report && selected && <EvidencePanel report={report} hit={selected} onClose={() => setSelected(null)} />}
      </div>
    </div>
  );
}
