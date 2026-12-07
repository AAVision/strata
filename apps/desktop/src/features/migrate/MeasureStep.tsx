import { useEffect, useState } from "react";
import { AlertTriangle, ChevronDown, Eye, Loader2, Play, ShieldCheck } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/page";
import { errorMessage } from "@/lib/api";
import { migrateApi, type Candidate, type Category, type LowerMode, type Sample, type SelfCheck } from "@/lib/migrateApi";
import { CATEGORY, CATEGORY_ORDER, fmt, groups, locId, locLabel, type Group } from "@/lib/migrateWords";
import { cn } from "@/lib/utils";
import type { ProfileState } from "./MigratePanel";

const GROUP_STYLE: Record<Group, { bar: string; text: string; label: string }> = {
  clean: { bar: "bg-ok", text: "text-ok", label: "clean" },
  fixable: { bar: "bg-accent", text: "text-accent", label: "fixable" },
  person: { bar: "bg-bad", text: "text-bad", label: "needs a person" },
  empty: { bar: "bg-muted-foreground/30", text: "text-muted-foreground", label: "empty" },
};

export function RulesCheck({ check, runCheck }: { check: { result?: SelfCheck; error?: string; loading?: boolean }; runCheck: () => void }) {
  const r = check.result;
  const ok = r && r.mismatches.length === 0;
  return (
    <div className={cn("rounded-lg border p-3 text-xs", ok ? "border-ok/30 bg-ok/5" : r || check.error ? "border-bad/30 bg-bad/5" : "border-border bg-card")}>
      <div className="flex flex-wrap items-center gap-2">
        {check.loading ? <Loader2 className="size-4 animate-spin text-accent" /> : ok ? <ShieldCheck className="size-4 text-ok" /> : <AlertTriangle className={cn("size-4", r || check.error ? "text-bad" : "text-muted-foreground")} />}
        <div className="min-w-0 flex-1">
          <div className="font-medium">
            {check.loading
              ? "Checking the cleaning rules on your server…"
              : ok
                ? `Rules check passed: your PostgreSQL ${r.server_version} and Strata agree on all ${r.checked} checks`
                : r
                  ? `Rules check failed: ${r.mismatches.length} of ${r.checked} results differ. Exporting is blocked.`
                  : check.error
                    ? `Rules check could not run: ${check.error}`
                    : "Rules check"}
          </div>
          <div className="text-muted-foreground">
            Tricky test values (spaces, invisible characters, case, punctuation, names, mailto:) are cleaned and matched by PostgreSQL and
            by Strata. Every number and every script relies on them agreeing.
          </div>
        </div>
        {!check.loading && (
          <Button size="sm" variant="outline" onClick={runCheck}>
            {r ? "Run again" : "Run"}
          </Button>
        )}
      </div>
      {r && r.mismatches.length > 0 && (
        <table className="mt-2 w-full font-mono text-[11px]">
          <thead className="text-muted-foreground">
            <tr>
              <th className="text-left font-normal">input</th>
              <th className="text-left font-normal">Strata</th>
              <th className="text-left font-normal">PostgreSQL</th>
            </tr>
          </thead>
          <tbody>
            {r.mismatches.slice(0, 20).map((m) => (
              <tr key={`${m.mode}-${m.input}`}>
                <td>{JSON.stringify(m.input)}</td>
                <td>
                  {m.expected_category} {JSON.stringify(m.expected_cleaned)}
                </td>
                <td>
                  {m.server_category} {JSON.stringify(m.server_cleaned)}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

function StackBar({ g, total }: { g: Record<Group, number>; total: number }) {
  return (
    <div className="flex h-2 w-full overflow-hidden rounded-full bg-muted">
      {(["clean", "fixable", "person", "empty"] as Group[]).map((k) =>
        g[k] > 0 ? <div key={k} className={GROUP_STYLE[k].bar} style={{ width: `${(g[k] / Math.max(1, total)) * 100}%` }} title={`${GROUP_STYLE[k].label}: ${fmt(g[k])}`} /> : null,
      )}
    </div>
  );
}

function Examples({ sessionId, c, mode, cat }: { sessionId: string; c: Candidate; mode: LowerMode; cat: Category }) {
  const [rows, setRows] = useState<Sample[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    migrateApi
      .samples(sessionId, c.location, mode, cat)
      .then((r) => alive && setRows(r))
      .catch((e) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [sessionId, c.location, mode, cat]);
  if (error) return <div className="text-bad">{error}</div>;
  if (!rows) return <Loader2 className="size-3.5 animate-spin" />;
  const show = (s: string) => JSON.stringify(s);
  return (
    <table className="w-full font-mono text-[11px]">
      <tbody>
        {rows.map((s, i) => (
          <tr key={i} className="border-b border-border/40 last:border-0">
            <td className="py-0.5 pr-3 [overflow-wrap:anywhere]">{show(s.raw)}</td>
            <td className="w-6 text-muted-foreground">→</td>
            <td className={cn("py-0.5 [overflow-wrap:anywhere]", CATEGORY[cat].group === "person" ? "text-muted-foreground line-through" : "text-ok")}>{show(s.cleaned)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Row({ sessionId, c, mode, st }: { sessionId: string; c: Candidate; mode: LowerMode; st: ProfileState | undefined }) {
  const [open, setOpen] = useState(false);
  const [peek, setPeek] = useState<Category | null>(null);
  const p = st?.profile;
  const g = p ? groups(p) : null;
  return (
    <div className="rounded-lg border border-border bg-card">
      <button className="flex w-full items-center gap-3 px-3 py-2 text-left text-xs" onClick={() => p && setOpen(!open)} disabled={!p}>
        <span className="w-64 shrink-0 font-mono [overflow-wrap:anywhere]" title={locId(c.location)}>
          {locLabel(c.location)}
        </span>
        <span className="min-w-0 flex-1">
          {st?.loading ? (
            <span className="inline-flex items-center gap-1.5 text-muted-foreground">
              <Loader2 className="size-3.5 animate-spin" /> counting every row…
            </span>
          ) : st?.error ? (
            <span className="text-bad">{st.error}</span>
          ) : p && g ? (
            <StackBar g={g} total={p.total} />
          ) : (
            <span className="text-muted-foreground">not measured yet</span>
          )}
        </span>
        {p && g && (
          <span className="flex shrink-0 gap-3 tabular-nums">
            {(["clean", "fixable", "person"] as Group[]).map((k) => (
              <span key={k} className={cn("w-32 whitespace-nowrap text-right", g[k] ? GROUP_STYLE[k].text : "text-muted-foreground")}>
                {fmt(g[k])} <span className="text-[10px]">{GROUP_STYLE[k].label}</span>
              </span>
            ))}
            <span className="w-28 whitespace-nowrap text-right text-muted-foreground">{fmt(p.total)} rows</span>
          </span>
        )}
        {p && <ChevronDown className={cn("size-4 shrink-0 text-muted-foreground transition-transform", open && "rotate-180")} />}
      </button>
      {open && p && (
        <div className="space-y-1 border-t border-border px-3 py-2 text-xs">
          {CATEGORY_ORDER.filter((k) => (p.counts[k] ?? 0) > 0).map((k) => {
            const C = CATEGORY[k];
            return (
              <div key={k}>
                <div className="flex items-center gap-2">
                  <span className={cn("size-2 shrink-0 rounded-full", GROUP_STYLE[C.group].bar)} />
                  <span className="w-44 font-medium">{C.label}</span>
                  <span className="w-20 text-right tabular-nums">{fmt(p.counts[k])}</span>
                  <span className="min-w-0 flex-1 truncate text-muted-foreground" title={C.hint}>
                    {C.hint}
                  </span>
                  {k !== "null" && (
                    <button className="inline-flex items-center gap-1 text-[11px] text-accent hover:underline" onClick={() => setPeek(peek === k ? null : k)}>
                      <Eye className="size-3" /> {peek === k ? "hide" : "examples"}
                    </button>
                  )}
                </div>
                {peek === k && (
                  <div className="my-1 ml-4 rounded-md bg-muted/40 p-2">
                    <Examples sessionId={sessionId} c={c} mode={mode} cat={k} />
                  </div>
                )}
              </div>
            );
          })}
          <p className="pt-1 text-[10px] text-muted-foreground">
            Exact counts over all {fmt(p.total)} rows ({(p.elapsed_ms / 1000).toFixed(1)} s). Examples are fetched live and shown on screen only; they are never saved.
          </p>
        </div>
      )}
    </div>
  );
}

export function MeasureStep({
  sessionId,
  chosen,
  mode,
  onMode,
  profiles,
  setProfiles,
  check,
  runCheck,
}: {
  sessionId: string;
  chosen: Candidate[];
  mode: LowerMode;
  onMode: (m: LowerMode) => void;
  profiles: Record<string, ProfileState>;
  setProfiles: React.Dispatch<React.SetStateAction<Record<string, ProfileState>>>;
  check: { result?: SelfCheck; error?: string; loading?: boolean };
  runCheck: () => void;
}) {
  const [busy, setBusy] = useState(false);

  // The rules check is quick and everything depends on it: run it on arrival.
  useEffect(() => {
    if (!check.result && !check.loading && !check.error) runCheck();
  }, [check, runCheck]);

  async function measureAll() {
    setBusy(true);
    const todo = chosen.filter((c) => !profiles[locId(c.location)]?.profile);
    // Two at a time (the session has two connections).
    let i = 0;
    const worker = async () => {
      while (i < todo.length) {
        const c = todo[i++];
        if (!c) break;
        const id = locId(c.location);
        setProfiles((p) => ({ ...p, [id]: { loading: true } }));
        try {
          const profile = await migrateApi.profile(sessionId, c.location, mode);
          setProfiles((p) => ({ ...p, [id]: { profile } }));
        } catch (e) {
          setProfiles((p) => ({ ...p, [id]: { error: errorMessage(e) } }));
        }
      }
    };
    await Promise.all([worker(), worker()]);
    setBusy(false);
  }

  const measured = chosen.filter((c) => profiles[locId(c.location)]?.profile);
  const totals = measured.reduce(
    (acc, c) => {
      const g = groups(profiles[locId(c.location)]!.profile!);
      return { clean: acc.clean + g.clean, fixable: acc.fixable + g.fixable, person: acc.person + g.person, empty: acc.empty + g.empty };
    },
    { clean: 0, fixable: 0, person: 0, empty: 0 },
  );

  return (
    <div className="mx-auto max-w-5xl space-y-4">
      <RulesCheck check={check} runCheck={runCheck} />

      <div className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-card p-3 text-xs">
        <div className="min-w-0 flex-1">
          <div className="font-medium">Count every row exactly</div>
          <div className="text-muted-foreground">One read-only pass per place. Large tables can take a while; each query stops after 30 seconds.</div>
        </div>
        <label className="flex items-center gap-2">
          <span className="text-muted-foreground">Lowercase</span>
          <Segmented<LowerMode>
            value={mode}
            onChange={onMode}
            size="xs"
            options={[
              { value: "whole", label: "whole address", title: "John.Doe@Example.COM → john.doe@example.com (what every big provider does)" },
              { value: "domain_only", label: "domain only", title: "John.Doe@Example.COM → John.Doe@example.com (strict reading of the standard)" },
            ]}
          />
        </label>
        <Button size="sm" onClick={() => void measureAll()} disabled={busy || measured.length === chosen.length}>
          {busy ? <Loader2 className="animate-spin" /> : <Play />} {measured.length === 0 ? "Measure all" : measured.length === chosen.length ? "All measured" : "Measure the rest"}
        </Button>
      </div>

      {measured.length > 0 && (
        <div className="grid grid-cols-2 gap-2 md:grid-cols-4">
          {(["clean", "fixable", "person", "empty"] as Group[]).map((k) => (
            <div key={k} className="rounded-lg border border-border bg-card px-3 py-2">
              <div className="text-[11px] text-muted-foreground">{k === "person" ? "Need a person" : k === "fixable" ? "Fixable automatically" : k === "clean" ? "Already clean" : "Empty"}</div>
              <div className={cn("text-xl font-semibold tabular-nums", GROUP_STYLE[k].text)}>{fmt(totals[k])}</div>
            </div>
          ))}
        </div>
      )}

      <div className="space-y-1.5">
        {chosen.map((c) => (
          <Row key={locId(c.location)} sessionId={sessionId} c={c} mode={mode} st={profiles[locId(c.location)]} />
        ))}
      </div>
      <p className="text-[11px] text-muted-foreground">
        Fixable values are cleaned automatically by the plan. Values that need a person (two addresses in one field, or not a valid
        address) are never changed; the plan lists them with a query to find them.
      </p>
    </div>
  );
}
