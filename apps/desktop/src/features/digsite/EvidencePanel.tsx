import { useEffect, useMemo, useState } from "react";
import { Eye, Loader2, X } from "lucide-react";
import { BAND_PLAIN, FEATURE_TITLE, changeLine, columnKindPlain, describeBoundary, isHashLabel, plainLabel, shortTable, skipPlain, when } from "@/lib/digsiteWords";
import { erasApi, type Boundary, type EraReport, type FeatureChange, type Share, type TableEras } from "@/lib/erasApi";
import type { Hit } from "@/lib/strata";
import { cn } from "@/lib/utils";

// The sidebar speaks plain language only: no hashes, ids, statistics or SQL.

function PlainBox({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div className="rounded-lg border border-accent/30 bg-accent/5 p-3">
      <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-accent">{title}</div>
      <div className="space-y-1.5 text-[13px] leading-snug">{children}</div>
    </div>
  );
}

function NextSteps({ items }: { items: string[] }) {
  return (
    <div>
      <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">What to check next</div>
      <ul className="list-disc space-y-0.5 pl-4 text-xs">
        {items.map((i) => (
          <li key={i}>{i}</li>
        ))}
      </ul>
    </div>
  );
}

function Pct({ v }: { v: number }) {
  return <span className="tabular-nums">{v < 0.01 && v > 0 ? "<1" : Math.round(v * 100)}%</span>;
}

function Side({ title, n, shares, c, revealed }: { title: string; n: number; shares: Share[]; c: FeatureChange; revealed: Record<string, string> }) {
  let hidden = 0;
  return (
    <div className="min-w-0 flex-1">
      <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">
        {title} <span className="font-normal normal-case tracking-normal">· {Math.round(n).toLocaleString("en")} rows looked at</span>
      </div>
      {shares.length === 0 && <div className="text-muted-foreground">nothing</div>}
      {shares.slice(0, 5).map((s) => {
        const p = plainLabel(c.feature, s.label, revealed, isHashLabel(s.label) && !revealed[s.label] ? hidden++ : 0);
        return (
          <div key={s.label} className="mb-1">
            <div className="flex items-baseline gap-1.5">
              <span className={cn("min-w-0 flex-1 text-xs [overflow-wrap:anywhere]", p.muted && "text-muted-foreground")}>{p.quoted ? `“${p.text}”` : p.text}</span>
              <span className="shrink-0 text-[11px] text-muted-foreground">
                <Pct v={s.share} />
              </span>
            </div>
            <div className="h-1.5 rounded-full bg-muted">
              <div className="h-full rounded-full bg-accent/70" style={{ width: `${Math.max(2, s.share * 100)}%` }} />
            </div>
          </div>
        );
      })}
    </div>
  );
}

function ChangeCard({ c, revealed }: { c: FeatureChange; revealed: Record<string, string> }) {
  return (
    <div className="rounded-lg border border-border p-3">
      <div className="mb-0.5 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">
        {c.column} · {FEATURE_TITLE[c.feature]}
      </div>
      <p className="mb-2 text-[13px] font-medium leading-snug">
        {changeLine(c)}
        {c.gradual ? ", slowly over a while." : "."}
      </p>
      <div className="flex gap-4">
        <Side title="Before" n={c.n_before} shares={c.before} c={c} revealed={revealed} />
        <Side title="After" n={c.n_after} shares={c.after} c={c} revealed={revealed} />
      </div>
      <p className="mt-2 text-[11px] text-muted-foreground">
        {c.persistence >= 0.95 ? "The new habit has stayed ever since." : c.persistence >= 0.6 ? "The new habit stayed for most of the time after." : "The new habit faded again later."}
      </p>
    </div>
  );
}

/** Live lookup of the real values behind private value labels (screen only). */
function useRevealed(sessionId: string | null, t: TableEras, b: Boundary) {
  const key = `${t.table}|${b.id}`;
  const [state, setState] = useState<{ key: string; values: Record<string, string>; available: boolean | null }>({ key: "", values: {}, available: null });
  const wanted = useMemo(() => {
    const out = new Map<string, Set<string>>();
    for (const c of b.changes) {
      if (c.feature !== "values") continue;
      for (const s of [...c.before, ...c.after]) {
        if (isHashLabel(s.label)) {
          const set = out.get(c.column) ?? new Set<string>();
          set.add(s.label);
          out.set(c.column, set);
        }
      }
    }
    return out;
  }, [b]);

  useEffect(() => {
    if (!sessionId || !t.axis || wanted.size === 0) return;
    const axis = t.axis;
    const idx = [...new Set([b.last_window - 1, b.last_window, b.first_window, b.first_window + 1])].filter((i) => i >= 0 && i < t.windows.length);
    const ranges = idx.map((i) => [t.windows[i]!.lo, t.windows[i]!.hi] as [number, number]);
    let alive = true;
    Promise.all(
      [...wanted.entries()].map(([column, labels]) =>
        erasApi.reveal({
          session_id: sessionId,
          table: t.table,
          column,
          kind: t.columns.find((c) => c.name === column)?.kind ?? "text",
          axis,
          ranges,
          labels: [...labels],
        }),
      ),
    )
      .then((rs) => {
        if (!alive) return;
        const values = Object.assign({}, ...rs.map((r) => r.values)) as Record<string, string>;
        setState({ key, values, available: rs.every((r) => r.available) });
      })
      .catch(() => alive && setState({ key, values: {}, available: false }));
    return () => {
      alive = false;
    };
  }, [sessionId, t, b, wanted, key]);

  const needed = wanted.size > 0;
  const loading = needed && !!sessionId && !!t.axis && state.key !== key;
  return { values: state.key === key ? state.values : {}, available: state.key === key ? state.available : null, loading, needed };
}

function BoundaryView({ r, t, b, sessionId }: { r: EraReport; t: TableEras; b: Boundary; sessionId: string | null }) {
  const fault = r.faults.find((f) => f.is_fault && f.members.some((m) => m.table === t.table && m.boundary === b.id));
  const shared = fault ? [...new Set(fault.members.map((m) => m.table).filter((x) => x !== t.table))] : [];
  const rev = useRevealed(sessionId, t, b);
  const demo = r.source.startsWith("synthetic demo");
  return (
    <div className="space-y-3">
      <div>
        <div className="text-[11px] text-muted-foreground">A change in {shortTable(t.table)}</div>
        <h3 className="text-base font-semibold leading-tight">{when(b).replace(/^on /, "On ").replace(/^between /, "Between ").replace(/^gradually /, "Gradually, ")}</h3>
        <span
          className={cn(
            "mt-1 inline-block rounded-full px-2 py-px text-[11px] font-medium",
            b.band === "high" ? "bg-ok/15 text-ok" : b.band === "medium" ? "bg-accent/15 text-accent" : "bg-warn/15 text-warn",
          )}
          title={BAND_PLAIN[b.band].hint}
        >
          {BAND_PLAIN[b.band].label}
        </span>
      </div>
      <PlainBox title="In plain words">
        <p>{describeBoundary(t.table, b)}</p>
        <p className="text-xs text-muted-foreground">
          Rows created before this moment and rows created after it follow different habits.{" "}
          {b.gradual ? "Both habits are mixed for a while, as in a slow rollout or a backfill." : "The switch is sudden, as after a release or a data migration."}
        </p>
      </PlainBox>
      <NextSteps
        items={[
          `Look at releases, data migrations or feature switches ${when(b)}.`,
          "Open one row from before and one from after in Séance to compare them.",
          shared.length > 0
            ? `${shared.map(shortTable).join(", ")} changed at the same moment: look for one release that touched ${shared.length === 1 ? "both tables" : "all of them"}.`
            : b.gradual
              ? "A slow change can be a background job still filling in data."
              : "No other table changed at this moment, so look for a change specific to this table.",
        ]}
      />
      {rev.needed && (
        <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
          {rev.loading ? <Loader2 className="size-3 animate-spin" /> : <Eye className="size-3" />}
          {demo
            ? "Example data: values are shown as they are."
            : !sessionId
              ? "Connect to this database to see the actual values."
              : rev.loading
                ? "Reading the actual values from your database…"
                : rev.available === false
                  ? "The actual values cannot be shown for this report."
                  : "Actual values are read live from your database and shown only here; they are never saved."}
        </div>
      )}
      <div className="text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">What changed, column by column</div>
      <div className="space-y-2">
        {b.changes.map((c) => (
          <ChangeCard key={`${c.column}-${c.feature}`} c={c} revealed={rev.values} />
        ))}
      </div>
      <p className="text-[11px] text-muted-foreground">This shows what changed in the rows Strata looked at, and when. It cannot say why.</p>
    </div>
  );
}

export function EvidencePanel({ report, hit, onClose, sessionId = null }: { report: EraReport; hit: Hit; onClose: () => void; sessionId?: string | null }) {
  let body: React.ReactNode = null;
  if (hit.kind === "boundary") {
    const t = report.tables.find((x) => x.table === hit.table);
    const b = t?.boundaries.find((x) => x.id === hit.id);
    if (t && b) body = <BoundaryView key={`${t.table}-${b.id}`} r={report} t={t} b={b} sessionId={sessionId} />;
  } else if (hit.kind === "fossil") {
    const t = report.tables.find((x) => x.table === hit.table);
    const f = t?.fossils.find((x) => x.window === hit.window);
    if (t && f) {
      body = (
        <div className="space-y-3">
          <div>
            <div className="text-[11px] text-muted-foreground">A short oddity in {shortTable(t.table)}</div>
            <h3 className="text-base font-semibold leading-tight">
              {f.lo_label.slice(0, 10)}
              {f.hi_label.slice(0, 10) !== f.lo_label.slice(0, 10) ? ` to ${f.hi_label.slice(0, 10)}` : ""}
            </h3>
          </div>
          <PlainBox title="In plain words">
            <p>
              For a short stretch, {f.columns.join(", ")} looked different from the rows just before and just after. Then things went back to
              normal, so this is not a new era.
            </p>
            <p className="text-xs text-muted-foreground">Common causes: an incident, a bulk import, a test run, or a bug that was quickly fixed.</p>
          </PlainBox>
          <NextSteps
            items={[
              "Check incidents, imports or one-off scripts on those dates.",
              "Open a row from that stretch in Séance and compare it with a normal row.",
            ]}
          />
        </div>
      );
    }
  } else if (hit.kind === "fault") {
    const f = report.faults.find((x) => x.id === hit.id);
    if (f) {
      body = (
        <div className="space-y-3">
          <div>
            <div className="text-[11px] text-muted-foreground">A shared change</div>
            <h3 className="text-base font-semibold leading-tight">
              {f.tables.length} tables changed around {f.lo_label.slice(0, 10)}
            </h3>
          </div>
          <PlainBox title="In plain words">
            <p>
              {f.is_fault
                ? "These tables changed at the same moment. That is very unlikely to be chance, so one release or data migration probably touched them all."
                : "These tables changed at about the same time, but this could still be a coincidence."}
            </p>
          </PlainBox>
          <ul className="space-y-1 text-xs">
            {f.members.map((m) => (
              <li key={`${m.table}-${m.boundary}`} className="rounded-md border border-border px-2 py-1">
                <span className="font-medium">{shortTable(m.table)}</span>
                <span className="text-muted-foreground"> · {m.columns.join(", ")}</span>
              </li>
            ))}
          </ul>
          <NextSteps items={["Find the release or migration from that day.", "Click each table's change on the canvas to see what changed in it."]} />
          <p className="text-[11px] text-muted-foreground">Changing together does not mean one change caused another.</p>
        </div>
      );
    }
  } else {
    const t = report.tables.find((x) => x.table === hit.table);
    if (t) {
      body = (
        <div className="space-y-3">
          <div>
            <div className="text-[11px] text-muted-foreground">Table</div>
            <h3 className="text-base font-semibold leading-tight [overflow-wrap:anywhere]">{shortTable(t.table)}</h3>
          </div>
          {t.skipped ? (
            <PlainBox title="Why it was skipped">
              <p>This table was not looked at: {skipPlain(t.skipped)}.</p>
            </PlainBox>
          ) : (
            <PlainBox title="In plain words">
              <p>
                {t.boundaries.length === 0
                  ? "Old and new rows of this table look alike: no change found."
                  : `This table changed ${t.boundaries.length} time${t.boundaries.length === 1 ? "" : "s"}, so its rows fall into ${t.boundaries.length + 1} periods with different habits.`}
              </p>
              {t.axis && <p className="text-xs text-muted-foreground">Strata reads when each row was created from the “{t.axis.column}” column.</p>}
              <p className="text-xs text-muted-foreground">{t.sampled_rows.toLocaleString("en")} rows were looked at, spread over the whole timeline.</p>
            </PlainBox>
          )}
          {t.columns.length > 0 && (
            <div>
              <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">Columns Strata watched</div>
              <ul className="space-y-0.5 text-xs">
                {t.columns.map((c) => (
                  <li key={c.name} className="flex gap-2">
                    <span className="font-medium [overflow-wrap:anywhere]">{c.name}</span>
                    <span className="text-muted-foreground">{columnKindPlain(c.class)}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      );
    }
  }
  return (
    <aside className="relative w-[400px] shrink-0 overflow-auto border-l border-border bg-card p-4">
      <button className="absolute right-3 top-3 text-muted-foreground hover:text-foreground" onClick={onClose} aria-label="Close">
        <X className="size-4" />
      </button>
      {body ?? <p className="text-muted-foreground">Nothing selected.</p>}
    </aside>
  );
}
