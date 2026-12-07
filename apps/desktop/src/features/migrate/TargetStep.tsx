import { useEffect, useMemo, useState } from "react";
import { FileCode2, Loader2, Star } from "lucide-react";
import { Button } from "@/components/ui/button";
import { errorMessage } from "@/lib/api";
import { migrateApi, type Action, type Candidate, type Location, type LowerMode, type MigProgress, type Plan } from "@/lib/migrateApi";
import { ACTION, fmt, groups, locId, locLabel } from "@/lib/migrateWords";
import { cn } from "@/lib/utils";
import type { ProfileState } from "./MigratePanel";

export function TargetStep({
  sessionId,
  chosen,
  profiles,
  target,
  onTarget,
  actions,
  setActions,
  mode,
  progress,
  runRef,
  onPlan,
}: {
  sessionId: string;
  chosen: Candidate[];
  profiles: Record<string, ProfileState>;
  target: Location | null;
  onTarget: (t: Location) => void;
  actions: Record<string, Action>;
  setActions: React.Dispatch<React.SetStateAction<Record<string, Action>>>;
  mode: LowerMode;
  progress: MigProgress | null;
  runRef: React.MutableRefObject<string | null>;
  onPlan: (p: Plan) => void;
}) {
  const [reasons, setReasons] = useState<Record<string, string>>({});
  const [fill, setFill] = useState(true);
  const [building, setBuilding] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const plain = chosen.filter((c) => c.location.json_path.length === 0);
  const targetId = target ? locId(target) : null;
  const sources = useMemo(() => chosen.filter((c) => locId(c.location) !== targetId), [chosen, targetId]);

  // Strata's suggestion for every source, whenever the target changes.
  useEffect(() => {
    if (!target) return;
    let alive = true;
    migrateApi
      .suggest(
        sessionId,
        target,
        sources.map((s) => s.location),
      )
      .then((list) => {
        if (!alive) return;
        setActions((prev) => {
          const next: Record<string, Action> = {};
          for (const s of list) next[s.location] = prev[s.location] ?? s.action;
          return next;
        });
        setReasons(Object.fromEntries(list.map((s) => [s.location, s.reason])));
      })
      .catch((e) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [sessionId, target, sources, setActions]);

  const anyCompare = sources.some((s) => actions[locId(s.location)] === "compare");

  async function build() {
    if (!target) return;
    const id = `plan-${Date.now()}`;
    runRef.current = id;
    setBuilding(true);
    setError(null);
    try {
      const plan = await migrateApi.plan(sessionId, id, {
        target,
        sources: sources.map((s) => ({ location: s.location, action: actions[locId(s.location)] ?? "ignore" })),
        mode,
        fill_target: fill && anyCompare,
      });
      onPlan(plan);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      runRef.current = null;
      setBuilding(false);
    }
  }

  return (
    <div className="mx-auto max-w-5xl space-y-5">
      <section>
        <h3 className="mb-1 text-sm font-medium">Which column should be the one true email?</h3>
        <p className="mb-2 text-xs text-muted-foreground">
          Every other place will be cleaned, linked to it, or compared with it. Usually the email column of your users or accounts
          table. Strata suggests one (★).
        </p>
        <div className="grid gap-1.5 md:grid-cols-2">
          {plain.map((c) => {
            const id = locId(c.location);
            const p = profiles[id]?.profile;
            const g = p ? groups(p) : null;
            return (
              <button
                key={id}
                onClick={() => onTarget(c.location)}
                className={cn(
                  "flex items-center gap-3 rounded-lg border px-3 py-2 text-left text-xs transition-colors",
                  id === targetId ? "border-accent bg-accent/10 ring-2 ring-accent/20" : "border-border bg-card hover:bg-muted",
                )}
              >
                <span className={cn("flex size-4 shrink-0 items-center justify-center rounded-full border", id === targetId ? "border-accent" : "border-border")}>
                  {id === targetId && <span className="size-2 rounded-full bg-accent" />}
                </span>
                <span className="min-w-0 flex-1">
                  <span className="block font-mono [overflow-wrap:anywhere]">{locLabel(c.location)}</span>
                  <span className="block text-[10px] text-muted-foreground">
                    {g ? `${fmt(p?.total)} rows · ${fmt(g.clean + g.fixable)} usable addresses` : `≈${fmt(c.row_estimate)} rows`}
                  </span>
                </span>
              </button>
            );
          })}
        </div>
        {plain.length === 0 && <p className="text-xs text-warn">Select at least one plain column (not a JSON key) in step 1.</p>}
      </section>

      {target && sources.length > 0 && (
        <section>
          <h3 className="mb-1 text-sm font-medium">What happens to the other places</h3>
          <p className="mb-2 text-xs text-muted-foreground">Strata suggests an action for each from your schema. Change any of them.</p>
          <div className="overflow-hidden rounded-lg border border-border bg-card">
            {sources.map((s) => {
              const id = locId(s.location);
              const a = actions[id] ?? "ignore";
              return (
                <div key={id} className="flex flex-wrap items-center gap-3 border-b border-border/60 px-3 py-2 text-xs last:border-0">
                  <span className="min-w-0 flex-1 font-mono [overflow-wrap:anywhere]">{locLabel(s.location)}</span>
                  <select
                    className="h-7 rounded-md border border-border bg-card px-1.5 text-xs"
                    value={a}
                    onChange={(e) => setActions((p) => ({ ...p, [id]: e.target.value as Action }))}
                    title={ACTION[a].hint}
                  >
                    {(Object.keys(ACTION) as Action[]).map((k) => (
                      <option key={k} value={k} disabled={k === "normalize" && s.location.json_path.length > 0}>
                        {ACTION[k].label}
                      </option>
                    ))}
                  </select>
                  <span className="w-full text-[11px] text-muted-foreground md:w-80">
                    {ACTION[a].hint}
                    {reasons[id] && (
                      <span className="block">
                        <Star className="mr-0.5 inline size-3 text-accent" />
                        Suggested: {reasons[id]}
                      </span>
                    )}
                  </span>
                </div>
              );
            })}
          </div>
          {anyCompare && (
            <label className="mt-2 flex items-start gap-2 text-xs">
              <input type="checkbox" checked={fill} onChange={(e) => setFill(e.target.checked)} className="mt-0.5" />
              <span>
                Fill empty target addresses from rows that reference them
                <span className="block text-[11px] text-muted-foreground">
                  Only when all those rows agree on one address and no other target row already uses it.
                </span>
              </span>
            </label>
          )}
        </section>
      )}

      {error && <div className="rounded-md border border-bad/30 bg-bad/5 px-3 py-2 text-xs text-bad">{error}</div>}

      <div className="flex items-center gap-3 border-t border-border pt-3">
        <p className="min-w-0 flex-1 text-[11px] text-muted-foreground">
          Building the plan counts every change exactly with read-only queries. Nothing is changed in your database.
        </p>
        {building && (
          <span className="inline-flex max-w-96 items-center gap-1.5 truncate text-[11px] text-muted-foreground">
            <Loader2 className="size-3.5 shrink-0 animate-spin text-accent" /> {progress?.what || "Starting…"}
          </span>
        )}
        <Button onClick={() => void build()} disabled={!target || building}>
          <FileCode2 /> Build the plan
        </Button>
      </div>
    </div>
  );
}
