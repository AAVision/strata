import { useEffect, useState } from "react";
import { Check, CircleSlash, Database, GitCompareArrows, Layers, Loader2, Save, Square, TableProperties } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { ScanPhase } from "@/lib/erasApi";
import { shortTable, skipPlain } from "@/lib/digsiteWords";
import { clock, etaSeconds, fraction, PHASES, type ScanState } from "@/lib/scanProgress";
import { cn } from "@/lib/utils";

const STEP: Record<ScanPhase, { title: string; icon: typeof Database; what: string; demo?: string }> = {
  catalog: {
    title: "Read the schema",
    icon: Database,
    what: "Listing your tables and, for each one, the column that tells when a row was created (like created_at, or a time-ordered UUIDv7 id).",
    demo: "Generating small synthetic tables in memory. No database is touched.",
  },
  sample: {
    title: "Sample each table",
    icon: TableProperties,
    what: "Each table's timeline is cut into slices. A few rows are read from every slice and their columns are summarised: which values, which formats, how many are empty.",
  },
  compare: {
    title: "Compare over time",
    icon: GitCompareArrows,
    what: "Neighbouring slices are compared. Where a column starts to look different and stays different, that is a change point. Change points that happen at the same moment in several tables are grouped.",
  },
  save: {
    title: "Save the report",
    icon: Save,
    what: "Storing the report on this computer so you can open it again later. Only counts and hashes are stored, never row values.",
  },
};

function Stepper({ phase, demo }: { phase: ScanPhase; demo: boolean }) {
  // The demo is never saved, so it has three steps.
  const steps = demo ? PHASES.filter((p) => p !== "save") : PHASES;
  const at = steps.indexOf(phase);
  return (
    <ol className="flex items-start">
      {steps.map((p, i) => {
        const S = STEP[p];
        const state = i < at ? "done" : i === at ? "now" : "next";
        const last = i === steps.length - 1;
        return (
          <li key={p} className={cn("flex items-start", !last && "flex-1")}>
            <div className="flex w-28 shrink-0 flex-col items-center gap-1.5 text-center">
              <div
                className={cn(
                  "flex size-8 items-center justify-center rounded-full border transition-colors",
                  state === "done" && "border-ok/40 bg-ok/15 text-ok",
                  state === "now" && "border-accent bg-accent/15 text-accent ring-4 ring-accent/10",
                  state === "next" && "border-border text-muted-foreground",
                )}
              >
                {state === "done" ? <Check className="size-4" /> : state === "now" ? <Loader2 className="size-4 animate-spin" /> : <S.icon className="size-4" />}
              </div>
              <div className={cn("text-[11px] leading-tight", state === "next" ? "text-muted-foreground" : "font-medium")}>
                <span className="text-muted-foreground">{i + 1}.</span> {S.title}
              </div>
            </div>
            {!last && <div className={cn("mt-4 h-0.5 flex-1 rounded-full transition-colors", i < at ? "bg-ok/50" : "bg-border")} />}
          </li>
        );
      })}
    </ol>
  );
}

/**
 * Full-size loader for a running scan: the stages, overall progress from real
 * events, the tables being read right now, and a feed of finished tables.
 */
export function ScanLoader({ state, startedAt, demo, onCancel }: { state: ScanState; startedAt: number; demo: boolean; onCancel?: () => void }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 500);
    return () => window.clearInterval(t);
  }, []);
  const elapsed = Math.max(0, (now - startedAt) / 1000);
  const f = fraction(state);
  const eta = etaSeconds(state, elapsed);
  const step = STEP[state.phase];
  const pct = f === null ? null : Math.round(f * 100);

  return (
    <div className="mx-auto mt-6 max-w-2xl space-y-5">
      <div className="flex items-center gap-3">
        <div className="flex size-10 items-center justify-center rounded-lg bg-accent/12 text-accent">
          <Layers className="size-5" />
        </div>
        <div className="min-w-0 flex-1">
          <div className="font-medium">{demo ? "Running the demo scan" : "Scanning your tables"}</div>
          <div className="text-[11px] text-muted-foreground">
            Read-only: Strata only reads, in small batched queries. You can keep using the app.
          </div>
        </div>
        {onCancel && (
          <Button size="sm" variant="outline" onClick={onCancel}>
            <Square /> Cancel
          </Button>
        )}
      </div>

      <div className="rounded-xl border border-border bg-card p-4">
        <Stepper phase={state.phase} demo={demo} />
        <div className="mt-4 rounded-lg bg-muted/50 px-3 py-2 text-xs">
          <span className="font-medium">Now: {step.title.toLowerCase()}. </span>
          <span className="text-muted-foreground">{state.phase === "catalog" && demo ? step.demo : step.what}</span>
        </div>
      </div>

      <div className="space-y-1.5">
        <div className="flex items-baseline gap-3 text-xs">
          <span className="font-medium tabular-nums">
            {state.total > 0 ? `${state.done} of ${state.total} tables` : "Counting tables…"}
          </span>
          {state.total > 0 && (
            <span className="text-muted-foreground">
              {state.changes} change point{state.changes === 1 ? "" : "s"} found so far
              {state.skipped > 0 && ` · ${state.skipped} skipped`}
            </span>
          )}
          <span className="ml-auto tabular-nums text-muted-foreground">
            {clock(elapsed)}
            {eta !== null && ` · about ${clock(eta)} left`}
          </span>
        </div>
        <div className="h-2 overflow-hidden rounded-full bg-muted">
          {pct === null ? (
            <div className="h-full w-1/4 animate-[strata-slide_1.2s_ease-in-out_infinite] rounded-full bg-accent/70" />
          ) : (
            <div className="h-full rounded-full bg-accent transition-[width] duration-300" style={{ width: `${Math.max(2, pct)}%` }} />
          )}
        </div>
      </div>

      {state.active.length > 0 && (
        <div className="space-y-1.5">
          <div className="text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Reading now</div>
          {state.active.map((a) => (
            <div key={a.table} className="flex items-center gap-3 rounded-lg border border-border bg-card px-3 py-2 text-xs">
              <Loader2 className="size-3.5 shrink-0 animate-spin text-accent" />
              <span className="min-w-0 truncate font-mono font-medium" title={a.table}>
                {a.table}
              </span>
              <div className="ml-auto flex w-48 shrink-0 items-center gap-2">
                <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                  <div className="h-full rounded-full bg-accent/70 transition-[width] duration-200" style={{ width: a.total ? `${(a.done / a.total) * 100}%` : "0%" }} />
                </div>
                <span className="w-20 text-right tabular-nums text-[10px] text-muted-foreground" title="Each slice is one stretch of the table's timeline">
                  {a.total ? `slice ${a.done}/${a.total}` : "planning"}
                </span>
              </div>
            </div>
          ))}
        </div>
      )}

      {state.finished.length > 0 && (
        <div className="space-y-1">
          <div className="text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Done</div>
          <ul className="max-h-56 space-y-0.5 overflow-auto rounded-lg border border-border bg-card p-1.5">
            {state.finished.slice(0, 50).map((t) => (
              <li key={t.table} className="flex items-center gap-2 rounded px-2 py-1 text-xs">
                {t.skipped ? <CircleSlash className="size-3.5 shrink-0 text-muted-foreground" /> : <Check className="size-3.5 shrink-0 text-ok" />}
                <span className="font-mono" title={t.table}>
                  {shortTable(t.table)}
                </span>
                <span className={cn("ml-auto truncate text-[11px]", t.skipped ? "text-muted-foreground" : t.boundaries ? "text-warn" : "text-muted-foreground")} title={t.skipped ?? undefined}>
                  {t.skipped
                    ? `skipped: ${skipPlain(t.skipped)}`
                    : t.boundaries
                      ? `${t.boundaries} change point${t.boundaries === 1 ? "" : "s"}`
                      : "no change, data looks the same over time"}
                </span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
