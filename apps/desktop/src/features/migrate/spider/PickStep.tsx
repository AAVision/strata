import { useMemo, useState } from "react";
import { Bug, KeyRound, Loader2, Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type { Location } from "@/lib/migrateApi";
import { fmt, locId, locLabel } from "@/lib/migrateWords";
import type { PickColumn, SpiderOptions } from "@/lib/spiderApi";
import { cn } from "@/lib/utils";

const TIMEOUTS = [
  { v: 120, label: "2 min" },
  { v: 600, label: "10 min" },
  { v: 1800, label: "30 min" },
  { v: 3600, label: "60 min" },
];

/** Step 1: pick the column everyone should agree with. */
export function PickStep({
  columns,
  loading,
  error,
  original,
  onOriginal,
  options,
  onOptions,
  onStart,
}: {
  columns: PickColumn[] | null;
  loading: boolean;
  error: string | null;
  original: Location | null;
  onOriginal: (l: Location) => void;
  options: SpiderOptions;
  onOptions: (o: SpiderOptions) => void;
  onStart: () => void;
}) {
  const [q, setQ] = useState("");
  const list = useMemo(() => {
    const s = q.trim().toLowerCase();
    const all = columns ?? [];
    const hit = s ? all.filter((c) => locId(c.location).toLowerCase().includes(s)) : all;
    return hit.slice(0, 300);
  }, [columns, q]);
  const candidates = Math.max(0, (columns?.length ?? 1) - 1);
  const tables = new Set((columns ?? []).map((c) => `${c.location.schema}.${c.location.table}`)).size;

  return (
    <div className="mx-auto max-w-5xl space-y-4">
      <div className="rounded-lg border border-border bg-card p-4">
        <div className="mb-1 flex items-center gap-2 font-medium">
          <Bug className="size-4 text-accent" /> Which column holds the values everyone should agree with?
        </div>
        <p className="text-xs text-muted-foreground">
          Pick the column you trust, for example <span className="font-mono">users.email</span>, <span className="font-mono">customers.phone</span> or{" "}
          <span className="font-mono">products.sku</span>. The spider then reads every other place in the database and finds where the same values are
          kept, and how they differ.
        </p>
      </div>

      <div className="grid gap-4 md:grid-cols-[1fr_300px]">
        <div className="rounded-lg border border-border bg-card">
          <div className="relative border-b border-border p-2">
            <Search className="pointer-events-none absolute left-4 top-4 size-3.5 text-muted-foreground" />
            <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search tables and columns" className="h-8 pl-8 text-xs" spellCheck={false} autoFocus />
          </div>
          <div className="max-h-[420px] overflow-auto">
            {loading && (
              <p className="flex items-center gap-2 p-3 text-xs text-muted-foreground">
                <Loader2 className="size-3.5 animate-spin" /> Reading the list of columns…
              </p>
            )}
            {error && <p className="p-3 text-xs text-bad">{error}</p>}
            {list.map((c) => {
              const id = locId(c.location);
              const on = original && locId(original) === id;
              return (
                <button
                  key={id}
                  onClick={() => onOriginal(c.location)}
                  className={cn("flex w-full items-center gap-3 border-b border-border/50 px-3 py-1.5 text-left text-xs last:border-0", on ? "bg-accent/12" : "hover:bg-muted")}
                >
                  <span className={cn("flex size-3.5 shrink-0 items-center justify-center rounded-full border", on ? "border-accent" : "border-border")}>
                    {on && <span className="size-1.5 rounded-full bg-accent" />}
                  </span>
                  <span className="min-w-0 flex-1 font-mono [overflow-wrap:anywhere]">{locLabel(c.location)}</span>
                  {c.is_key && <KeyRound className="size-3 shrink-0 text-muted-foreground" aria-label="primary key" />}
                  <span className="w-36 shrink-0 truncate text-muted-foreground">{c.location.data_type}</span>
                  <span className="w-24 shrink-0 text-right tabular-nums text-muted-foreground">≈{fmt(Math.max(0, c.row_estimate))} rows</span>
                </button>
              );
            })}
            {columns && list.length === 0 && <p className="p-3 text-xs text-muted-foreground">No column matches.</p>}
          </div>
        </div>

        <div className="space-y-3">
          <div className="rounded-lg border border-border bg-card p-3 text-xs">
            <div className="mb-1 font-medium">What the spider will do</div>
            <ol className="list-decimal space-y-1 pl-4 text-muted-foreground">
              <li>Read the chosen column once.</li>
              <li>Look at the first 2,000 rows of every other text, number and id column ({fmt(candidates)} in {fmt(tables)} tables), and inside JSON.</li>
              <li>
                Read <span className="text-foreground">every row</span> of each place that shares values, and compare every value exactly.
              </li>
              <li>Where a copy belongs to a row of the original's table, compare it with that row's value.</li>
            </ol>
            <p className="mt-2 text-muted-foreground">Read-only. Full reads put load on the database: prefer a replica or quiet hours.</p>
          </div>
          <div className="space-y-2 rounded-lg border border-border bg-card p-3 text-xs">
            <label className="flex items-center justify-between gap-2">
              <span>Longest single read</span>
              <select
                className="h-7 rounded-md border border-border bg-card px-1.5"
                value={options.timeout_secs}
                onChange={(e) => onOptions({ ...options, timeout_secs: Number(e.target.value) })}
              >
                {TIMEOUTS.map((t) => (
                  <option key={t.v} value={t.v}>
                    {t.label}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={options.include_json} onChange={(e) => onOptions({ ...options, include_json: e.target.checked })} />
              Also look inside JSON columns
            </label>
          </div>
          <Button className="w-full" disabled={!original} onClick={onStart}>
            <Bug /> Start the spider{original ? ` on ${locLabel(original)}` : ""}
          </Button>
        </div>
      </div>
    </div>
  );
}
