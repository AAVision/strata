import { useEffect, useMemo, useState } from "react";
import { AlertTriangle, ArrowLeft, Download, FileCode2, Loader2, Star, UserRound } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/page";
import { errorMessage } from "@/lib/api";
import type { MigProgress, Scripts, SelfCheck } from "@/lib/migrateApi";
import { fmt, locId, locLabel } from "@/lib/migrateWords";
import { spiderApi, type CopyAction, type GenericPlan, type Level, type SpiderReport } from "@/lib/spiderApi";
import { differently } from "@/lib/spiderWords";
import { cn } from "@/lib/utils";
import { RulesCheck } from "../MeasureStep";
import { CopyButton } from "../PlanStep";

const ACTIONS: Record<CopyAction, { label: string; hint: string }> = {
  align: { label: "Align to the original", hint: "Values written differently (spaces, case, format) get the original's exact spelling." },
  sync: { label: "Copy from its own row", hint: "Each row gets the value of the original row it belongs to. Also fixes stale copies." },
  link: { label: "Link to the original row", hint: "Adds a column pointing at the original row with the same value. The values stay as they are." },
  ignore: { label: "Leave alone", hint: "Not part of this migration." },
};

type FileKey = keyof Scripts;

/** Step 4: choose what to do with each copy, then the checked plan. */
export function FixStep({
  sessionId,
  report,
  timeout,
  check,
  runCheck,
  progress,
  runRef,
  onBack,
}: {
  sessionId: string;
  report: SpiderReport;
  timeout: number;
  check: { result?: SelfCheck; error?: string; loading?: boolean };
  runCheck: () => void;
  progress: MigProgress | null;
  runRef: React.MutableRefObject<string | null>;
  onBack: () => void;
}) {
  const copies = useMemo(() => report.copies.filter((x) => x.kind !== "weak" && !x.error), [report]);
  const [actions, setActions] = useState<Record<string, CopyAction>>({});
  const [reasons, setReasons] = useState<Record<string, string>>({});
  const [levels, setLevels] = useState<Level[]>(["spaces", "case", "format"]);
  const [clean, setClean] = useState(false);
  const [plan, setPlan] = useState<GenericPlan | null>(null);
  const [scripts, setScripts] = useState<Scripts | null>(null);
  const [file, setFile] = useState<FileKey>("readme");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);

  useEffect(() => {
    if (!check.result && !check.loading && !check.error) runCheck();
  }, [check, runCheck]);

  useEffect(() => {
    let alive = true;
    spiderApi
      .suggest(
        sessionId,
        report.original,
        copies.map((x) => ({ location: x.location, linked: x.linked })),
      )
      .then((list) => {
        if (!alive) return;
        setActions(Object.fromEntries(list.map((s) => [s.location, s.action])));
        setReasons(Object.fromEntries(list.map((s) => [s.location, s.reason])));
      })
      .catch((e) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [sessionId, report, copies]);

  useEffect(() => {
    if (!plan) return;
    let alive = true;
    spiderApi
      .scripts(plan)
      .then((s) => alive && setScripts(s))
      .catch((e) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [plan]);

  async function build() {
    const id = `gplan-${Date.now()}`;
    runRef.current = id;
    setBusy(true);
    setError(null);
    setPlan(null);
    setScripts(null);
    setSaved(null);
    try {
      setPlan(
        await spiderApi.plan(sessionId, id, {
          original: report.original,
          copies: copies.map((x) => ({ location: x.location, action: actions[locId(x.location)] ?? "ignore" })),
          align_levels: levels,
          clean_original: clean,
          timeout_secs: timeout,
        }),
      );
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      runRef.current = null;
      setBusy(false);
    }
  }

  const rulesOk = !!check.result && check.result.mismatches.length === 0;
  const total = plan?.steps.reduce((a, s) => a + (s.expected ?? 0), 0) ?? 0;
  const toggle = (l: Level) => setLevels((v) => (v.includes(l) ? v.filter((x) => x !== l) : [...v, l]));

  return (
    <div className="mx-auto max-w-5xl space-y-5">
      <div className="flex items-center gap-2">
        <Button size="sm" variant="outline" onClick={onBack}>
          <ArrowLeft /> Back to the analysis
        </Button>
        <span className="text-xs text-muted-foreground">
          Make every copy agree with <span className="font-mono text-foreground">{locLabel(report.original)}</span>
        </span>
      </div>

      <section>
        <h3 className="mb-1 text-sm font-medium">What to do with each copy</h3>
        <p className="mb-2 text-xs text-muted-foreground">Strata suggests an action from your schema (★). Change any of them.</p>
        <div className="overflow-hidden rounded-lg border border-border bg-card">
          {copies.map((x) => {
            const id = locId(x.location);
            const a = actions[id] ?? "ignore";
            return (
              <div key={id} className="flex flex-wrap items-center gap-3 border-b border-border/60 px-3 py-2 text-xs last:border-0">
                <span className="min-w-0 flex-1">
                  <span className="block font-mono [overflow-wrap:anywhere]">{locLabel(x.location)}</span>
                  <span className="block text-[10px] text-muted-foreground">
                    {fmt(differently(x))} written differently
                    {x.linked ? ` · ${fmt(x.linked.counts.different ?? 0)} disagree with their own row` : ""}
                  </span>
                </span>
                <select
                  className="h-7 rounded-md border border-border bg-card px-1.5 text-xs"
                  value={a}
                  onChange={(e) => {
                    setActions((p) => ({ ...p, [id]: e.target.value as CopyAction }));
                    setPlan(null);
                  }}
                >
                  {(Object.keys(ACTIONS) as CopyAction[]).map((k) => (
                    <option key={k} value={k} disabled={(k === "align" || k === "sync") && x.location.json_path.length > 0} title={ACTIONS[k].hint}>
                      {ACTIONS[k].label}
                    </option>
                  ))}
                </select>
                <span className="w-full text-[11px] text-muted-foreground md:w-80">
                  {ACTIONS[a].hint}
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
        <div className="mt-3 flex flex-wrap items-center gap-x-5 gap-y-2 text-xs">
          <span className="text-muted-foreground">“Align” fixes values that differ by:</span>
          {(["spaces", "case", "format"] as Level[]).map((l) => (
            <label key={l} className="flex items-center gap-1.5">
              <input type="checkbox" checked={levels.includes(l)} onChange={() => toggle(l)} />
              {l === "spaces" ? "extra spaces" : l === "case" ? "upper/lower case" : "format (punctuation)"}
            </label>
          ))}
        </div>
        <label className="mt-2 flex items-start gap-2 text-xs">
          <input type="checkbox" checked={clean} onChange={(e) => setClean(e.target.checked)} className="mt-0.5" />
          <span>
            Also clean the original (remove invisible characters and extra spaces)
            <span className="block text-[11px] text-muted-foreground">Copies then get the cleaned spelling.</span>
          </span>
        </label>
      </section>

      <div className="flex items-center gap-3 border-t border-border pt-3">
        <p className="min-w-0 flex-1 text-[11px] text-muted-foreground">Building the plan counts every change exactly with read-only queries. Nothing is changed.</p>
        {busy && (
          <span className="inline-flex max-w-96 items-center gap-1.5 truncate text-[11px] text-muted-foreground">
            <Loader2 className="size-3.5 shrink-0 animate-spin text-accent" /> {progress?.what || "Starting…"}
          </span>
        )}
        <Button onClick={() => void build()} disabled={busy || copies.length === 0}>
          <FileCode2 /> Build the plan
        </Button>
      </div>
      {error && <div className="rounded-md border border-bad/30 bg-bad/5 px-3 py-2 text-xs text-bad">{error}</div>}

      {plan && (
        <>
          <div className="grid grid-cols-2 gap-2 md:grid-cols-3">
            <div className="rounded-lg border border-border bg-card px-3 py-2">
              <div className="text-[11px] text-muted-foreground">Rows the script changes</div>
              <div className="text-xl font-semibold tabular-nums text-accent">{fmt(total)}</div>
            </div>
            <div className="rounded-lg border border-border bg-card px-3 py-2">
              <div className="text-[11px] text-muted-foreground">Left for a person</div>
              <div className={cn("text-xl font-semibold tabular-nums", plan.reviews.length ? "text-bad" : "text-ok")}>{fmt(plan.reviews.reduce((a, r) => a + r.count, 0))}</div>
            </div>
            <div className="rounded-lg border border-border bg-card px-3 py-2">
              <div className="text-[11px] text-muted-foreground">Safety</div>
              <div className="text-xs font-medium">Stops if any count differs</div>
              <div className="text-[10px] text-muted-foreground">backups + rollback script</div>
            </div>
          </div>
          <section>
            <h3 className="mb-2 text-sm font-medium">What the script does, in order</h3>
            <ol className="space-y-1.5">
              {plan.steps.map((s) => (
                <li key={s.n} className="flex items-start gap-3 rounded-lg border border-border bg-card px-3 py-2 text-xs">
                  <span className="flex size-6 shrink-0 items-center justify-center rounded-full bg-accent/15 text-[11px] font-semibold text-accent">{s.n}</span>
                  <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{s.title}</span>
                  <span className="shrink-0 tabular-nums">{s.expected === null ? <span className="text-warn">not counted</span> : <span className="font-medium">{fmt(s.expected)} rows</span>}</span>
                </li>
              ))}
            </ol>
          </section>
          {plan.reviews.length > 0 && (
            <section>
              <h3 className="mb-1 text-sm font-medium">Left for a person</h3>
              <p className="mb-2 text-xs text-muted-foreground">Never changed by the script. Copy the query to list the rows.</p>
              <div className="space-y-1.5">
                {plan.reviews.map((r, i) => (
                  <div key={i} className="flex items-start gap-2 rounded-lg border border-border bg-card px-3 py-2 text-xs">
                    <UserRound className="mt-0.5 size-3.5 shrink-0 text-bad" />
                    <span className="min-w-0 flex-1">{r.title}</span>
                    <CopyButton text={`${r.list_sql};`} />
                  </div>
                ))}
              </div>
            </section>
          )}
          {plan.warnings.length > 0 && (
            <div className="rounded-lg border border-warn/30 bg-warn/5 p-3 text-xs">
              {plan.warnings.map((w) => (
                <div key={w} className="flex gap-2">
                  <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-warn" /> {w}
                </div>
              ))}
            </div>
          )}
          <RulesCheck check={check} runCheck={runCheck} />
          <section className="rounded-lg border border-border bg-card">
            <div className="flex flex-wrap items-center gap-2 border-b border-border px-3 py-2">
              <Segmented<FileKey>
                value={file}
                onChange={setFile}
                size="xs"
                options={[
                  { value: "readme", label: "README" },
                  { value: "dry_run", label: "1-dry-run.sql" },
                  { value: "migrate", label: "2-migrate.sql" },
                  { value: "rollback", label: "3-rollback.sql" },
                ]}
              />
              {scripts && <CopyButton text={scripts[file]} label="Copy file" />}
              <div className="flex-1" />
              <Button
                size="sm"
                disabled={!rulesOk || !scripts}
                title={rulesOk ? "Writes README and three SQL files to a new folder in Downloads" : "The rules check must pass first"}
                onClick={() => {
                  setError(null);
                  spiderApi.export(plan).then(setSaved).catch((e) => setError(errorMessage(e)));
                }}
              >
                <Download /> Save the files
              </Button>
            </div>
            {saved && (
              <div className="border-b border-border bg-ok/5 px-3 py-2 text-xs text-ok">
                Saved to <span className="font-mono">{saved}</span>. Run <span className="font-mono">1-dry-run.sql</span> first.
              </div>
            )}
            <pre className="max-h-[28rem] overflow-auto whitespace-pre-wrap p-3 font-mono text-[11px] leading-relaxed [overflow-wrap:anywhere]">{scripts?.[file] ?? "…"}</pre>
          </section>
        </>
      )}
    </div>
  );
}
