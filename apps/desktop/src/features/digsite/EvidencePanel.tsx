import { X } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import type { Claim } from "@/lib/api";
import { BAND_PLAIN, changeLine, describeBoundary, shortTable, skipPlain, when } from "@/lib/digsiteWords";
import { FEATURE_LABEL, type Boundary, type EraReport, type FeatureChange, type Share } from "@/lib/erasApi";
import type { Hit } from "@/lib/strata";

function ShareBars({ title, shares }: { title: string; shares: Share[] }) {
  return (
    <div className="min-w-0 flex-1">
      <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">{title}</div>
      {shares.length === 0 && <div className="text-muted-foreground">–</div>}
      {shares.slice(0, 5).map((s) => (
        <div key={s.label} className="mb-0.5 flex items-center gap-1.5" title={`${s.label}: ${(s.share * 100).toFixed(1)}%`}>
          <div className="h-2 rounded-sm bg-accent/70" style={{ width: `${Math.max(2, s.share * 70)}px` }} />
          <span className="truncate font-mono text-[11px]">{s.label}</span>
          <span className="ml-auto text-[10px] text-muted-foreground">{(s.share * 100).toFixed(0)}%</span>
        </div>
      ))}
    </div>
  );
}

function PlainBox({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div className="rounded-md border border-accent/30 bg-accent/5 p-2.5">
      <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-accent">{title}</div>
      <div className="space-y-1">{children}</div>
    </div>
  );
}

function NextSteps({ items }: { items: string[] }) {
  return (
    <div>
      <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">What to check next</div>
      <ul className="list-disc space-y-0.5 pl-4 text-[11px]">
        {items.map((i) => (
          <li key={i}>{i}</li>
        ))}
      </ul>
    </div>
  );
}

function ChangeCard({ c }: { c: FeatureChange }) {
  return (
    <div className="rounded-md border border-border p-2.5">
      <div className="mb-1 flex items-center gap-2">
        <span className="font-mono font-medium">{c.column}</span>
        <span className="text-muted-foreground">· {FEATURE_LABEL[c.feature]}</span>
        {c.gradual && <Badge>gradual</Badge>}
      </div>
      <p className="mb-1 font-medium">{changeLine(c)}.</p>
      {c.note && <p className="mb-2 text-muted-foreground">{c.note}</p>}
      <div className="flex gap-3">
        <ShareBars title={`before (${Math.round(c.n_before)})`} shares={c.before} />
        <ShareBars title={`after (${Math.round(c.n_after)})`} shares={c.after} />
      </div>
      <div className="mt-1.5 flex flex-wrap gap-x-3 font-mono text-[10px] text-muted-foreground">
        <span>PSI {c.effect.toFixed(2)}</span>
        <span>q {c.q_adj < 1e-300 ? "<1e-300" : c.q_adj.toExponential(1)}</span>
        <span>persistence {(c.persistence * 100).toFixed(0)}%</span>
      </div>
      <p className="mt-1 text-[10px] text-muted-foreground">
        The bars show the share of sampled rows with each value (hashed) before and after the change.
      </p>
    </div>
  );
}

function claimFor(claims: Claim[], kind: string, table: string, lo: string): Claim | undefined {
  return claims.find((c) => c.kind === kind && c.statement.includes(table) && c.statement.includes(lo));
}

function Caveats({ claim }: { claim?: Claim }) {
  if (!claim || claim.caveats.length === 0) return null;
  return (
    <div className="flex flex-wrap gap-1">
      {claim.caveats.map((c) => (
        <span key={c} className="rounded bg-warn/10 px-1.5 py-px font-mono text-[10px] text-warn" title="see docs/limits.md">
          {c}
        </span>
      ))}
    </div>
  );
}

function BoundaryView({ r, table, b }: { r: EraReport; table: string; b: Boundary }) {
  const claim = claimFor(r.claims, "era_boundary", table, b.lo_label);
  const fault = r.faults.find((f) => f.is_fault && f.members.some((m) => m.table === table && m.boundary === b.id));
  const shared = fault ? [...new Set(fault.members.map((m) => m.table).filter((t) => t !== table))] : [];
  return (
    <div className="space-y-3">
      <div className="flex items-center gap-2">
        <Badge tone="inferred">INFERRED</Badge>
        <span className="font-semibold">{b.id}</span>
        <span className="text-muted-foreground">{table}</span>
      </div>
      <PlainBox title="In plain words">
        <p>{describeBoundary(table, b)}</p>
        <p className="text-muted-foreground">
          Rows created before this moment and rows created after it follow different habits.{" "}
          {b.gradual ? "Both habits are mixed for a while, as in a slow rollout or a backfill." : "The switch is sudden, as after a deploy or a migration."}{" "}
          Strata is <span className="text-foreground">{BAND_PLAIN[b.band].label}</span>: {BAND_PLAIN[b.band].hint.toLowerCase()}
        </p>
      </PlainBox>
      <NextSteps
        items={[
          `Look at deploys, migrations or feature flags ${when(b)}.`,
          "Open one row from before and one from after in Séance to compare them.",
          shared.length > 0
            ? `${shared.map(shortTable).join(", ")} changed at the same moment: look for one release that touched ${shared.length === 1 ? "both tables" : "all of them"}.`
            : b.gradual
              ? "A gradual change can be a backfill still running: check for background jobs."
              : "No other table changed at this moment, so look for a change specific to this table.",
        ]}
      />
      <p className="text-[11px] text-muted-foreground">{claim?.statement ?? `Column signatures change between ${b.lo_label} and ${b.hi_label}`}</p>
      <div className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-[11px]">
        <span className="text-muted-foreground">interval</span>
        <span className="font-mono">
          {b.lo_label} → {b.hi_label}
        </span>
        <span className="text-muted-foreground">shape</span>
        <span>{b.gradual ? "gradual (both conventions mixed over the interval)" : "abrupt"}</span>
        <span className="text-muted-foreground">confidence</span>
        <span>
          {b.band} · {(b.confidence * 100).toFixed(0)}% <span className="text-muted-foreground">(heuristic, not a probability)</span>
        </span>
        <span className="text-muted-foreground">refinement</span>
        <span>{b.refined ? `narrowed with ${b.refine_queries} probe queries` : (b.refine_note ?? (b.gradual ? "not applicable to gradual changes" : "not narrowed"))}</span>
      </div>
      <div className="text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">Column by column</div>
      <div className="space-y-2">
        {b.changes.map((c) => (
          <ChangeCard key={`${c.column}-${c.feature}`} c={c} />
        ))}
      </div>
      <details className="text-[11px] text-muted-foreground">
        <summary className="cursor-pointer">What do PSI, q and persistence mean?</summary>
        <ul className="mt-1 space-y-1">
          <li>
            <span className="font-mono text-foreground">PSI</span>: how different before and after are. Under 0.1 is small, 0.25 and
            above is a big shift.
          </li>
          <li>
            <span className="font-mono text-foreground">q</span>: how likely the difference is just chance, after correcting for
            testing many columns. Smaller means more sure.
          </li>
          <li>
            <span className="font-mono text-foreground">persistence</span>: how much of the later timeline keeps the new habit. 100% means
            it never went back.
          </li>
        </ul>
      </details>
      <Caveats claim={claim} />
      <p className="text-[11px] text-muted-foreground">
        This says what changed in the sampled rows, never why.{" "}
        {r.source.startsWith("synthetic demo")
          ? "Value labels are shown because this demo data is synthetic; database scans show keyed hashes."
          : "Values are shown as keyed hashes; JSON key names and shapes are structural."}
      </p>
    </div>
  );
}

export function EvidencePanel({ report, hit, onClose }: { report: EraReport; hit: Hit; onClose: () => void }) {
  let body: React.ReactNode = null;
  if (hit.kind === "boundary") {
    const t = report.tables.find((x) => x.table === hit.table);
    const b = t?.boundaries.find((x) => x.id === hit.id);
    if (t && b) body = <BoundaryView r={report} table={t.table} b={b} />;
  } else if (hit.kind === "fossil") {
    const t = report.tables.find((x) => x.table === hit.table);
    const f = t?.fossils.find((x) => x.window === hit.window);
    if (t && f) {
      const claim = claimFor(report.claims, "era_fossil", t.table, f.lo_label);
      body = (
        <div className="space-y-2">
          <div className="flex items-center gap-2">
            <Badge tone="inferred">INFERRED</Badge>
            <span className="font-semibold">Fossil</span>
            <span className="text-muted-foreground">{t.table}</span>
          </div>
          <PlainBox title="In plain words">
            <p>
              For a short stretch, {f.columns.join(", ")} looked different, then went back to normal. Too short to be a new era.
            </p>
            <p className="text-muted-foreground">Common causes: an incident, a bulk import, a test run, or a bug that was quickly fixed.</p>
          </PlainBox>
          <p className="text-[11px] text-muted-foreground">{claim?.statement}</p>
          <p className="font-mono text-[11px]">
            {f.lo_label} → {f.hi_label}
          </p>
          <p className="text-[11px] text-muted-foreground">
            One window unlike neighbours that agree with each other ({f.features.map((x) => FEATURE_LABEL[x]).join(", ")}; PSI{" "}
            {f.effect.toFixed(2)}). Too short to be an era boundary.
          </p>
          <Caveats claim={claim} />
        </div>
      );
    }
  } else if (hit.kind === "fault") {
    const f = report.faults.find((x) => x.id === hit.id);
    if (f) {
      const claim = report.claims.find((c) => c.kind === "cross_table_fault" && c.statement.includes(f.lo_label));
      body = (
        <div className="space-y-2">
          <div className="flex items-center gap-2">
            <Badge tone="inferred">INFERRED</Badge>
            <span className="font-semibold">{f.id}</span>
            <span className="text-muted-foreground">{f.is_fault ? "cross-table fault" : "weak co-occurrence"}</span>
          </div>
          <PlainBox title="In plain words">
            <p>
              {f.tables.length} tables changed at about the same time ({f.lo_label.slice(0, 10)}).{" "}
              {f.is_fault ? "That is more than chance would explain, so one release or migration probably touched them all." : "This could still be a coincidence."}
            </p>
          </PlainBox>
          <p className="text-[11px] text-muted-foreground">{claim?.statement ?? `Boundaries in ${f.tables.length} tables fall within [${f.lo_label}, ${f.hi_label}]`}</p>
          <ul className="space-y-0.5 text-[11px]">
            {f.members.map((m) => (
              <li key={`${m.table}-${m.boundary}`} className="font-mono">
                {m.table} {m.boundary} · {m.columns.join(", ")}
              </li>
            ))}
          </ul>
          <p className="text-[11px] text-muted-foreground">
            Probability of this much co-occurrence by chance: {f.chance.toFixed(3)}
            {f.is_fault ? "" : " (above 0.05, so not called a fault)"}. A fault says the boundaries line up in time, not that one
            caused another.
          </p>
          <Caveats claim={claim} />
        </div>
      );
    }
  } else {
    const t = report.tables.find((x) => x.table === hit.table);
    if (t) {
      body = (
        <div className="space-y-2">
          <div className="font-semibold">{t.table}</div>
          {t.skipped && (
            <PlainBox title="Why it was skipped">
              <p>This table was not scanned: {skipPlain(t.skipped)}.</p>
              <p className="text-[11px] text-muted-foreground">{t.skipped}</p>
            </PlainBox>
          )}
          {!t.skipped && (
            <PlainBox title="In plain words">
              <p>
                {t.boundaries.length === 0
                  ? "No change found: old and new rows of this table look alike."
                  : `${t.boundaries.length} change point${t.boundaries.length === 1 ? "" : "s"}, so this table went through ${t.boundaries.length + 1} eras.`}
              </p>
            </PlainBox>
          )}
          {t.axis && (
            <p className="text-[11px]">
              <Badge tone={t.axis.user_selected ? "observed" : "inferred"}>{t.axis.user_selected ? "OBSERVED" : "INFERRED"}</Badge>{" "}
              axis <span className="font-mono">{t.axis.column}</span> ({t.axis.kind}): {t.axis.reasons.join("; ")}
            </p>
          )}
          <p className="text-[11px] text-muted-foreground">
            {t.windows.length} windows · {t.sampled_rows.toLocaleString("en")} sampled rows
            {t.plan_from_stats ? " · windows from pg_stats (as fresh as the last ANALYZE)" : ""}
          </p>
          {t.columns.length > 0 && (
            <table className="w-full text-[11px]">
              <tbody>
                {t.columns.map((c) => (
                  <tr key={c.name} className="border-b border-border/60">
                    <td className="py-0.5 font-mono">{c.name}</td>
                    <td className="text-muted-foreground">{c.class.replace("_", " ")}</td>
                    <td className="text-muted-foreground">{c.features.map((f) => FEATURE_LABEL[f]).join(", ")}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {t.notes.map((n) => (
            <p key={n} className="text-[11px] text-muted-foreground">
              {n}
            </p>
          ))}
        </div>
      );
    }
  }
  return (
    <aside className="relative w-[380px] shrink-0 overflow-auto border-l border-border bg-card p-4">
      <button className="absolute right-3 top-3 text-muted-foreground hover:text-foreground" onClick={onClose} aria-label="Close">
        <X className="size-4" />
      </button>
      {body ?? <p className="text-muted-foreground">Nothing selected.</p>}
    </aside>
  );
}
