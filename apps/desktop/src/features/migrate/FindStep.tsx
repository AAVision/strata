import { useMemo, useState } from "react";
import { Braces, Loader2, Search, Square, Tag, TextCursorInput } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { errorMessage } from "@/lib/api";
import { migrateApi, type Discovery, type FoundBy, type MigProgress } from "@/lib/migrateApi";
import { fmt, locId, locLabel } from "@/lib/migrateWords";
import { cn } from "@/lib/utils";

const FOUND: Record<FoundBy, { label: string; icon: typeof Tag; hint: string }> = {
  name: { label: "name", icon: Tag, hint: "The column (or JSON key) is named like an email" },
  values: { label: "values", icon: TextCursorInput, hint: "Sampled values look like email addresses" },
  json: { label: "JSON", icon: Braces, hint: "Found as a key inside a JSON column" },
};

export function FindStep({
  sessionId,
  discovery,
  selected,
  onSelected,
  onDiscovered,
  progress,
  runRef,
}: {
  sessionId: string;
  discovery: Discovery | null;
  selected: Set<string>;
  onSelected: (s: Set<string>) => void;
  onDiscovered: (d: Discovery) => void;
  progress: MigProgress | null;
  runRef: React.MutableRefObject<string | null>;
}) {
  const [running, setRunning] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [q, setQ] = useState("");

  async function run() {
    const id = `mig-${Date.now()}`;
    runRef.current = id;
    setRunning(id);
    setError(null);
    try {
      onDiscovered(await migrateApi.discover(sessionId, id));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      runRef.current = null;
      setRunning(null);
    }
  }

  const rows = useMemo(() => {
    const s = q.trim().toLowerCase();
    return (discovery?.candidates ?? []).filter((c) => !s || locId(c.location).toLowerCase().includes(s));
  }, [discovery, q]);

  const toggle = (id: string) => {
    const n = new Set(selected);
    if (n.has(id)) n.delete(id);
    else n.add(id);
    onSelected(n);
  };

  const pct = running && progress && progress.total > 0 ? Math.round((progress.done / progress.total) * 100) : null;

  return (
    <div className="mx-auto max-w-5xl space-y-4">
      <div className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-card p-3">
        <div className="min-w-0 flex-1 text-xs">
          <div className="font-medium">Search the whole database</div>
          <div className="text-muted-foreground">
            Looks at column names, reads up to 500 rows per table to check text values, and opens JSON columns to find email keys.
            Read-only; values are only counted.
          </div>
        </div>
        {running ? (
          <Button size="sm" variant="outline" onClick={() => void migrateApi.cancel(running)}>
            <Square /> Cancel
          </Button>
        ) : (
          <Button size="sm" onClick={() => void run()}>
            <Search /> {discovery ? "Search again" : "Find email columns"}
          </Button>
        )}
      </div>

      {running && (
        <div className="space-y-1 text-xs">
          <div className="flex items-center gap-2 text-muted-foreground">
            <Loader2 className="size-3.5 animate-spin text-accent" />
            {progress?.what ? (
              <span>
                Table {fmt(progress.done + 1)} of {fmt(progress.total)}: <span className="font-mono text-foreground">{progress.what}</span>
              </span>
            ) : (
              "Reading the list of tables…"
            )}
            {pct !== null && <span className="ml-auto tabular-nums">{pct}%</span>}
          </div>
          <div className="h-1.5 overflow-hidden rounded-full bg-muted">
            <div className="h-full rounded-full bg-accent transition-[width]" style={{ width: `${pct ?? 5}%` }} />
          </div>
        </div>
      )}

      {error && <div className="rounded-md border border-bad/30 bg-bad/5 px-3 py-2 text-xs text-bad">{error}</div>}

      {discovery && !running && (
        <>
          <div className="flex flex-wrap items-center gap-2 text-xs">
            <span className="font-medium">
              {discovery.candidates.length} place{discovery.candidates.length === 1 ? "" : "s"} found
            </span>
            <span className="text-muted-foreground">
              in {fmt(discovery.tables_scanned)} tables, {fmt(discovery.columns_checked)} columns checked
            </span>
            <div className="relative ml-auto w-56">
              <Search className="pointer-events-none absolute left-2.5 top-2 size-3.5 text-muted-foreground" />
              <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Filter" className="h-7 pl-8 text-xs" spellCheck={false} />
            </div>
            <Button size="sm" variant="outline" className="h-7" onClick={() => onSelected(new Set(discovery.candidates.filter((c) => c.suggested).map((c) => locId(c.location))))}>
              Select suggested
            </Button>
            <Button size="sm" variant="outline" className="h-7" onClick={() => onSelected(new Set(discovery.candidates.map((c) => locId(c.location))))}>
              All
            </Button>
            <Button size="sm" variant="outline" className="h-7" onClick={() => onSelected(new Set())}>
              None
            </Button>
          </div>

          {discovery.candidates.length === 0 ? (
            <p className="rounded-lg border border-dashed border-border p-6 text-center text-muted-foreground">
              No column looks like it holds email addresses.
            </p>
          ) : (
            <div className="overflow-hidden rounded-lg border border-border bg-card">
              <table className="w-full text-xs">
                <thead className="border-b border-border bg-muted/40 text-[11px] text-muted-foreground">
                  <tr>
                    <th className="w-8 px-3 py-2" />
                    <th className="px-2 py-2 text-left font-medium">Where</th>
                    <th className="px-2 py-2 text-left font-medium">Found by</th>
                    <th className="px-2 py-2 text-left font-medium" title="Share of sampled values that contain an address">
                      Values that are addresses
                    </th>
                    <th className="px-3 py-2 text-right font-medium">Rows (approx.)</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((c) => {
                    const id = locId(c.location);
                    const share = c.sampled > 0 ? c.looks_like / c.sampled : 0;
                    return (
                      <tr
                        key={id}
                        className={cn("cursor-pointer border-b border-border/60 last:border-0 hover:bg-muted/50", selected.has(id) && "bg-accent/5")}
                        onClick={() => toggle(id)}
                      >
                        <td className="px-3 py-1.5">
                          <input type="checkbox" checked={selected.has(id)} onChange={() => toggle(id)} onClick={(e) => e.stopPropagation()} aria-label={`select ${id}`} />
                        </td>
                        <td className="px-2 py-1.5">
                          <div className="font-mono [overflow-wrap:anywhere]" title={id}>
                            {locLabel(c.location)}
                          </div>
                          {c.note && <div className="text-[10px] text-warn">{c.note}</div>}
                        </td>
                        <td className="px-2 py-1.5">
                          <div className="flex flex-wrap gap-1">
                            {c.found_by.map((f) => {
                              const F = FOUND[f];
                              return (
                                <Badge key={f} title={F.hint} className="normal-case tracking-normal">
                                  <F.icon className="size-3" /> {F.label}
                                </Badge>
                              );
                            })}
                          </div>
                        </td>
                        <td className="px-2 py-1.5">
                          {c.sampled > 0 ? (
                            <div className="flex items-center gap-2">
                              <div className="h-1.5 w-20 overflow-hidden rounded-full bg-muted">
                                <div className={cn("h-full rounded-full", share >= 0.5 ? "bg-ok" : "bg-warn")} style={{ width: `${share * 100}%` }} />
                              </div>
                              <span className="tabular-nums text-muted-foreground">
                                {Math.round(share * 100)}% <span className="text-[10px]">({fmt(c.looks_like)} of {fmt(c.sampled)})</span>
                              </span>
                            </div>
                          ) : (
                            <span className="text-muted-foreground">no values sampled</span>
                          )}
                        </td>
                        <td className="px-3 py-1.5 text-right tabular-nums text-muted-foreground">{c.row_estimate >= 0 ? fmt(c.row_estimate) : "–"}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}

          {discovery.notes.length > 0 && (
            <details className="text-[11px] text-muted-foreground">
              <summary className="cursor-pointer">{discovery.notes.length} note(s)</summary>
              <ul className="mt-1 space-y-0.5">
                {discovery.notes.map((n) => (
                  <li key={n}>· {n}</li>
                ))}
              </ul>
            </details>
          )}
        </>
      )}

      {!discovery && !running && (
        <div className="mx-auto max-w-lg py-8 text-center text-xs text-muted-foreground">
          <p className="mb-2 text-sm text-foreground">Start by finding every place emails live.</p>
          <p>
            Columns called <span className="font-mono">email</span>, <span className="font-mono">contactEmail</span> or{" "}
            <span className="font-mono">user_mail</span>, oddly named text columns full of addresses, and keys like{" "}
            <span className="font-mono">payload.customer.email</span> inside JSON.
          </p>
        </div>
      )}
    </div>
  );
}
