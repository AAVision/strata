import { useEffect, useRef, useState } from "react";
import { Download, FlaskConical, History, Layers, Loader2, Play, Square } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { errorMessage } from "@/lib/api";
import { erasApi, type EraReport, type EraReportMeta, type ScanProgress, type Sensitivity } from "@/lib/erasApi";
import type { Hit } from "@/lib/strata";
import { EvidencePanel } from "./EvidencePanel";
import { StrataCanvas } from "./StrataCanvas";

const SENS: { v: Sensitivity; label: string; hint: string }[] = [
  { v: "conservative", label: "Conservative", hint: "q 0.01, 4 windows each side, PSI ≥ 0.25 (default: misses weak changes rather than inventing them)" },
  { v: "balanced", label: "Balanced", hint: "q 0.05, 3 windows, PSI ≥ 0.2" },
  { v: "sensitive", label: "Sensitive", hint: "q 0.1, 2 windows, PSI ≥ 0.1 (more boundaries, more false ones)" },
];

/**
 * The Dig Site: one stratum row per table on a shared time axis. Only real
 * scan results are drawn; with no scan there is nothing to show.
 * `sessionId` null = demo mode (synthetic in-memory data, no database).
 */
export function DigSitePanel({ sessionId }: { sessionId: string | null }) {
  const [sens, setSens] = useState<Sensitivity>("conservative");
  const [report, setReport] = useState<EraReport | null>(null);
  const [running, setRunning] = useState<string | null>(null);
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<Hit | null>(null);
  const [history, setHistory] = useState<EraReportMeta[]>([]);
  const runningRef = useRef<string | null>(null);

  useEffect(() => {
    let un: (() => void) | undefined;
    let alive = true;
    erasApi
      .onProgress((p) => {
        if (p.scan_id === runningRef.current) setProgress(p);
      })
      .then((f) => {
        if (alive) un = f;
        else f();
      })
      .catch(() => undefined);
    return () => {
      alive = false;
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

  async function run() {
    setError(null);
    setSelected(null);
    const id = `scan-${Date.now()}`;
    runningRef.current = id;
    setRunning(id);
    setProgress(null);
    try {
      const r = sessionId
        ? await erasApi.scan({ session_id: sessionId, scan_id: id, tables: [], sensitivity: sens })
        : await erasApi.demo(sens);
      setReport(r);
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
      const html = await erasApi.html(report);
      const url = URL.createObjectURL(new Blob([html], { type: "text/html" }));
      const a = document.createElement("a");
      a.href = url;
      a.download = `stratadb-eras-${report.generated_at.slice(0, 10)}.html`;
      a.click();
      URL.revokeObjectURL(url);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  const boundaries = report?.tables.reduce((n, t) => n + t.boundaries.length, 0) ?? 0;
  const faults = report?.faults.filter((f) => f.is_fault).length ?? 0;
  const demo = sessionId === null;

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-border px-4 py-2">
        <Layers className="size-4 text-accent" />
        <span className="font-medium">Dig Site</span>
        {demo && (
          <Badge tone="warn" title="Rows come from the fixture generator in memory; no database is read">
            synthetic demo
          </Badge>
        )}
        <div className="ml-2 flex overflow-hidden rounded-md border border-border">
          {SENS.map((s) => (
            <button
              key={s.v}
              title={s.hint}
              onClick={() => setSens(s.v)}
              className={`px-2.5 py-1 text-xs ${sens === s.v ? "bg-primary text-primary-foreground" : "hover:bg-muted"}`}
            >
              {s.label}
            </button>
          ))}
        </div>
        {running ? (
          <Button size="sm" variant="outline" onClick={() => void erasApi.cancel(running)} disabled={demo}>
            <Square /> Cancel
          </Button>
        ) : (
          <Button size="sm" onClick={() => void run()}>
            {demo ? <FlaskConical /> : <Play />} {demo ? "Run demo scan" : "Scan all tables"}
          </Button>
        )}
        {running && (
          <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
            <Loader2 className="size-3.5 animate-spin" />
            {progress?.type === "windows"
              ? `${progress.table}: window ${progress.done}/${progress.total}`
              : progress?.type === "table_started"
                ? `table ${progress.index + 1}/${progress.total}: ${progress.table}`
                : demo
                  ? "generating and scanning synthetic tables…"
                  : "reading catalog…"}
          </span>
        )}
        <div className="flex-1" />
        {!demo && history.length > 0 && (
          <label className="inline-flex items-center gap-1 text-xs text-muted-foreground">
            <History className="size-3.5" />
            <select
              className="rounded border border-border bg-card px-1.5 py-0.5 text-xs"
              value=""
              onChange={async (e) => {
                if (!e.target.value) return;
                try {
                  setSelected(null);
                  setReport(await erasApi.report(e.target.value));
                } catch (err) {
                  setError(errorMessage(err));
                }
              }}
            >
              <option value="">saved reports…</option>
              {history.map((h) => (
                <option key={h.id} value={h.id}>
                  {new Date(h.created_at * 1000).toLocaleString()} · {h.sensitivity} · {h.boundaries} b
                </option>
              ))}
            </select>
          </label>
        )}
        {report && (
          <Button size="sm" variant="outline" onClick={() => void exportHtml()}>
            <Download /> HTML
          </Button>
        )}
      </div>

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
              <div className="mb-1 font-medium">No core samples yet</div>
              <p className="text-muted-foreground">
                {demo
                  ? "The demo generates the synthetic fixture tables in memory and runs the same era engine on them. No database is touched."
                  : "A scan samples every table along its creation-time axis (read-only, index range probes, one short transaction per query) and draws where data conventions changed. Nothing is drawn until a scan has run."}
              </p>
            </div>
          )}
          {report && (
            <>
              <div className="mb-3 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
                <span>{report.source}</span>
                <span>
                  {report.tables.length} tables · {boundaries} boundaries · {faults} faults
                </span>
                <span>
                  sensitivity {report.options.params.sensitivity} (k={report.options.params.k}, q={report.options.params.q})
                </span>
                <span className="inline-flex items-center gap-1">
                  <span className="inline-block h-3 w-px bg-foreground" /> abrupt
                </span>
                <span className="inline-flex items-center gap-1">
                  <span className="inline-block h-3 w-0 border-l border-dashed border-foreground" /> gradual
                </span>
                <span className="inline-flex items-center gap-1">
                  <span className="inline-block size-2 rounded-full bg-observed" /> fossil
                </span>
                <span className="inline-flex items-center gap-1">
                  <span className="inline-block h-2.5 w-3 bg-inferred/40" /> fault
                </span>
              </div>
              <StrataCanvas report={report} selected={selected} onSelect={setSelected} />
              <ul className="mt-3 space-y-0.5 text-[11px] text-muted-foreground">
                {report.caveats.map((c) => (
                  <li key={c}>· {c}</li>
                ))}
              </ul>
            </>
          )}
        </div>
        {report && selected && <EvidencePanel report={report} hit={selected} onClose={() => setSelected(null)} />}
      </div>
    </div>
  );
}
