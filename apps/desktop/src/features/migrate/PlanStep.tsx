import { useEffect, useState } from "react";
import { AlertTriangle, ArrowLeft, Check, Copy, Download, UserRound } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/page";
import { errorMessage } from "@/lib/api";
import { migrateApi, type Plan, type Scripts, type SelfCheck } from "@/lib/migrateApi";
import { fmt } from "@/lib/migrateWords";
import { cn } from "@/lib/utils";
import { RulesCheck } from "./MeasureStep";

type FileKey = keyof Scripts;
const FILES: { value: FileKey; label: string }[] = [
  { value: "readme", label: "README" },
  { value: "dry_run", label: "1-dry-run.sql" },
  { value: "migrate", label: "2-migrate.sql" },
  { value: "rollback", label: "3-rollback.sql" },
];

export function CopyButton({ text, label = "Copy query" }: { text: string; label?: string }) {
  const [done, setDone] = useState(false);
  return (
    <button
      className="inline-flex items-center gap-1 text-[11px] text-accent hover:underline"
      onClick={() => {
        void navigator.clipboard.writeText(text).then(() => {
          setDone(true);
          window.setTimeout(() => setDone(false), 1500);
        });
      }}
    >
      {done ? <Check className="size-3" /> : <Copy className="size-3" />} {done ? "Copied" : label}
    </button>
  );
}

export function PlanStep({
  plan,
  check,
  runCheck,
  onBack,
}: {
  plan: Plan;
  check: { result?: SelfCheck; error?: string; loading?: boolean };
  runCheck: () => void;
  onBack: () => void;
}) {
  const [scripts, setScripts] = useState<Scripts | null>(null);
  const [file, setFile] = useState<FileKey>("readme");
  const [saved, setSaved] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    migrateApi
      .scripts(plan)
      .then((s) => alive && setScripts(s))
      .catch((e) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [plan]);

  const rulesOk = !!check.result && check.result.mismatches.length === 0;
  const changes = plan.steps.reduce((n, s) => n + (s.expected ?? 0), 0);
  const unknown = plan.steps.filter((s) => s.expected === null).length;
  const people = plan.reviews.reduce((n, r) => n + r.count, 0);

  async function save() {
    setError(null);
    try {
      setSaved(await migrateApi.export(plan));
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  return (
    <div className="mx-auto max-w-5xl space-y-5">
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="outline" onClick={onBack}>
          <ArrowLeft /> Change choices
        </Button>
        <span className="text-xs text-muted-foreground">
          Plan <span className="font-mono">{plan.id}</span> · {plan.created_at} · lowercase {plan.input.mode === "whole" ? "whole address" : "domain only"}
        </span>
      </div>

      <div className="grid grid-cols-2 gap-2 md:grid-cols-4">
        <div className="rounded-lg border border-border bg-card px-3 py-2">
          <div className="text-[11px] text-muted-foreground">Rows the script changes</div>
          <div className="text-xl font-semibold tabular-nums text-accent">{fmt(changes)}</div>
          {unknown > 0 && <div className="text-[10px] text-warn">+ {unknown} step(s) not counted</div>}
        </div>
        <div className="rounded-lg border border-border bg-card px-3 py-2">
          <div className="text-[11px] text-muted-foreground">Steps</div>
          <div className="text-xl font-semibold tabular-nums">{plan.steps.length}</div>
        </div>
        <div className="rounded-lg border border-border bg-card px-3 py-2">
          <div className="text-[11px] text-muted-foreground">Left for a person</div>
          <div className={cn("text-xl font-semibold tabular-nums", people ? "text-bad" : "text-ok")}>{fmt(people)}</div>
          <div className="text-[10px] text-muted-foreground">never changed by the script</div>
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
              <span className="min-w-0 flex-1">
                <span className="block [overflow-wrap:anywhere]">{s.title}</span>
                {s.why_unknown && <span className="block text-[11px] text-warn">Not counted: {s.why_unknown}. The script runs this step without a count check.</span>}
              </span>
              <span className="shrink-0 text-right tabular-nums">
                {s.expected === null ? <span className="text-warn">not counted</span> : <span className="font-medium">{fmt(s.expected)} rows</span>}
              </span>
            </li>
          ))}
        </ol>
      </section>

      {plan.comparisons.length > 0 && (
        <section>
          <h3 className="mb-2 text-sm font-medium">Places already linked to the target</h3>
          <div className="overflow-hidden rounded-lg border border-border bg-card">
            <table className="w-full text-xs">
              <thead className="border-b border-border bg-muted/40 text-[11px] text-muted-foreground">
                <tr>
                  <th className="px-3 py-1.5 text-left font-medium">Where</th>
                  <th className="px-3 py-1.5 text-right font-medium">Same address</th>
                  <th className="px-3 py-1.5 text-right font-medium">Different</th>
                  <th className="px-3 py-1.5 text-right font-medium">Target empty</th>
                  <th className="px-3 py-1.5 text-right font-medium">Empty or invalid here</th>
                </tr>
              </thead>
              <tbody>
                {plan.comparisons.map((c) => (
                  <tr key={c.location} className="border-b border-border/60 last:border-0">
                    <td className="px-3 py-1.5 font-mono">{c.location}</td>
                    <td className="px-3 py-1.5 text-right tabular-nums text-ok">{fmt(c.same)}</td>
                    <td className={cn("px-3 py-1.5 text-right tabular-nums", c.differ && "text-bad")}>{fmt(c.differ)}</td>
                    <td className="px-3 py-1.5 text-right tabular-nums">{fmt(c.target_empty)}</td>
                    <td className="px-3 py-1.5 text-right tabular-nums text-muted-foreground">{fmt(c.source_empty_or_bad)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}

      {plan.reviews.length > 0 && (
        <section>
          <h3 className="mb-1 text-sm font-medium">Left for a person</h3>
          <p className="mb-2 text-xs text-muted-foreground">
            The script never guesses. Copy a query, run it, and fix these by hand (before or after the migration).
          </p>
          <div className="space-y-1.5">
            {plan.reviews.map((r, i) => (
              <div key={i} className="rounded-lg border border-border bg-card px-3 py-2 text-xs">
                <div className="flex items-start gap-2">
                  <UserRound className="mt-0.5 size-3.5 shrink-0 text-bad" />
                  <div className="min-w-0 flex-1">
                    <div className="font-mono text-[11px] text-muted-foreground">{r.location}</div>
                    <div>{r.title}</div>
                  </div>
                  <CopyButton text={`${r.list_sql};`} />
                </div>
              </div>
            ))}
          </div>
          {plan.duplicate_samples.length > 0 && (
            <details className="mt-2 text-xs">
              <summary className="cursor-pointer text-muted-foreground">Examples of duplicates (shown on screen only)</summary>
              <ul className="mt-1 space-y-0.5 font-mono text-[11px]">
                {plan.duplicate_samples.map(([n, raws]) => (
                  <li key={n}>
                    {n} ← {raws.map((r) => JSON.stringify(r)).join(", ")}
                  </li>
                ))}
              </ul>
            </details>
          )}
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
          <Segmented<FileKey> value={file} onChange={setFile} size="xs" options={FILES} />
          {scripts && <CopyButton text={scripts[file]} label="Copy file" />}
          <div className="flex-1" />
          <Button size="sm" onClick={() => void save()} disabled={!rulesOk || !scripts} title={rulesOk ? "Writes README and three SQL files to a new folder in Downloads" : "Run the rules check first; it must pass"}>
            <Download /> Save the files
          </Button>
        </div>
        {saved && (
          <div className="border-b border-border bg-ok/5 px-3 py-2 text-xs text-ok">
            Saved to <span className="font-mono">{saved}</span>. Run <span className="font-mono">1-dry-run.sql</span> first.
          </div>
        )}
        {error && <div className="border-b border-border bg-bad/5 px-3 py-2 text-xs text-bad">{error}</div>}
        <pre className="max-h-[28rem] overflow-auto p-3 font-mono text-[11px] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]">{scripts?.[file] ?? "…"}</pre>
      </section>

      <section className="rounded-lg border border-border bg-muted/30 p-3 text-xs">
        <div className="mb-1 font-medium">How to run it</div>
        <ol className="list-decimal space-y-0.5 pl-5 text-muted-foreground">
          <li>Read 2-migrate.sql. Every step says what it changes and how many rows.</li>
          <li>
            Run <span className="font-mono text-foreground">psql "$DATABASE_URL" -f 1-dry-run.sql</span>. It does everything, prints the counts, and rolls back.
          </li>
          <li>If the counts match this page, run 2-migrate.sql. If the data changed meanwhile, it stops and changes nothing.</li>
          <li>To undo, run 3-rollback.sql. It restores from the backup tables the migration made.</li>
        </ol>
      </section>
    </div>
  );
}
