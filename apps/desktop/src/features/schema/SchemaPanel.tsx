import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { KeyRound, Link as LinkIcon, Loader2, RefreshCw, Search, TableProperties } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ClaimList } from "@/components/ClaimList";
import { api, type Table } from "@/lib/api";
import { useCommand } from "@/lib/useCommand";
import { cn, formatBytes, formatRows, matchesFilter } from "@/lib/utils";
import { useVirtualRows } from "@/lib/virtual";

const ROW_H = 30;

export function SchemaPanel({ sessionId }: { sessionId: string }) {
  const run = useCallback(() => api.discoverSchema(sessionId), [sessionId]);
  const { data: view, error, loading, reload: load } = useCommand(run);
  const [filter, setFilter] = useState("");
  const [picked, setPicked] = useState<number | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const filterRef = useRef<HTMLInputElement>(null);

  const tables = useMemo(
    () => (view?.snapshot.tables ?? []).filter((t) => matchesFilter(`${t.schema}.${t.name}`, filter)),
    [view, filter],
  );
  const range = useVirtualRows(listRef, tables.length, ROW_H);
  // Selection falls back to the first table until the user picks one.
  const selected = picked ?? view?.snapshot.tables[0]?.oid ?? null;
  const current = view?.snapshot.tables.find((t) => t.oid === selected) ?? null;

  // Keyboard: "/" focuses the filter; ↑/↓ move through the (filtered) list.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = document.activeElement instanceof HTMLInputElement || document.activeElement instanceof HTMLTextAreaElement;
      if (e.key === "/" && !typing) {
        e.preventDefault();
        filterRef.current?.focus();
        return;
      }
      if ((e.key === "ArrowDown" || e.key === "ArrowUp") && (!typing || document.activeElement === filterRef.current)) {
        if (tables.length === 0) return;
        e.preventDefault();
        const idx = tables.findIndex((t) => t.oid === selected);
        const next = e.key === "ArrowDown" ? Math.min(tables.length - 1, idx + 1) : Math.max(0, idx - 1);
        const t = tables[next];
        if (!t) return;
        setPicked(t.oid);
        const el = listRef.current;
        if (el) {
          const top = next * ROW_H;
          if (top < el.scrollTop) el.scrollTop = top;
          else if (top + ROW_H > el.scrollTop + el.clientHeight) el.scrollTop = top + ROW_H - el.clientHeight;
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [tables, selected]);

  if (loading && !view) {
    return (
      <div className="flex items-center gap-2 p-6 text-muted-foreground">
        <Loader2 className="size-4 animate-spin" /> Reading the system catalog…
      </div>
    );
  }
  if (error) {
    return (
      <div className="m-6 rounded-md border border-bad/40 bg-bad/5 p-4 text-bad">
        <div className="mb-2 font-medium">Schema discovery failed</div>
        <div className="text-xs">{error}</div>
        <Button variant="outline" size="sm" className="mt-3" onClick={load}>
          Retry
        </Button>
      </div>
    );
  }
  if (!view) return null;

  const snap = view.snapshot;
  const tableClaims = current
    ? view.claims.filter((c) => c.subject.schema === current.schema && c.subject.table === current.name)
    : [];

  return (
    <div className="flex h-full min-h-0">
      <aside className="flex w-80 shrink-0 flex-col border-r border-border">
        <div className="space-y-2 border-b border-border p-3">
          <div className="relative">
            <Search className="pointer-events-none absolute left-2.5 top-2.5 size-3.5 text-muted-foreground" />
            <Input
              ref={filterRef}
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder="Filter tables  ( / )"
              className="pl-8"
              spellCheck={false}
            />
          </div>
          <div className="flex items-center justify-between text-[11px] text-muted-foreground">
            <span>
              {tables.length.toLocaleString("en")} of {snap.tables.length.toLocaleString("en")} tables
              {snap.truncated && <span className="text-warn"> · truncated</span>}
            </span>
            <button onClick={load} className="inline-flex items-center gap-1 hover:text-foreground" disabled={loading}>
              <RefreshCw className={cn("size-3", loading && "animate-spin")} /> refresh
            </button>
          </div>
        </div>
        <div ref={listRef} className="min-h-0 flex-1 overflow-auto" role="listbox" aria-label="Tables">
          {tables.length === 0 ? (
            <p className="p-4 text-muted-foreground">{snap.tables.length === 0 ? "No user tables visible to this role." : "No tables match the filter."}</p>
          ) : (
            <div style={{ height: range.totalHeight, position: "relative" }}>
              <div style={{ transform: `translateY(${range.offsetTop}px)` }}>
                {tables.slice(range.start, range.end).map((t) => {
                  const unindexed = t.foreign_keys.filter((f) => !f.has_supporting_index).length;
                  return (
                    <button
                      key={t.oid}
                      role="option"
                      aria-selected={t.oid === selected}
                      onClick={() => setPicked(t.oid)}
                      style={{ height: ROW_H }}
                      className={cn(
                        "flex w-full items-center gap-2 px-3 text-left",
                        t.oid === selected ? "bg-accent/12" : "hover:bg-muted",
                      )}
                    >
                      <span className="min-w-0 flex-1 truncate font-mono text-xs">
                        <span className="text-muted-foreground">{t.schema}.</span>
                        {t.name}
                      </span>
                      {unindexed > 0 && <span className="size-1.5 rounded-full bg-warn" title={`${unindexed} FK without index`} />}
                      <span className="w-20 text-right text-[11px] tabular-nums text-muted-foreground">{formatRows(t.row_estimate)}</span>
                    </button>
                  );
                })}
              </div>
            </div>
          )}
        </div>
      </aside>
      <section className="min-w-0 flex-1 overflow-auto">
        {current ? <TableDetail table={current} /> : <p className="p-6 text-muted-foreground">Select a table.</p>}
        {current && (
          <div className="px-6 pb-8">
            <h3 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Claims about this table</h3>
            <ClaimList claims={tableClaims} />
          </div>
        )}
      </section>
    </div>
  );
}

function TableDetail({ table: t }: { table: Table }) {
  return (
    <div className="p-6">
      <div className="mb-1 flex items-center gap-2">
        <TableProperties className="size-4 text-accent" />
        <h2 className="font-mono text-base font-semibold">
          <span className="text-muted-foreground">{t.schema}.</span>
          {t.name}
        </h2>
        {t.kind === "p" && <Badge>partitioned</Badge>}
        {t.is_partition && <Badge>partition</Badge>}
      </div>
      <div className="mb-5 flex flex-wrap gap-x-4 text-xs text-muted-foreground">
        <span>~{formatRows(t.row_estimate)} rows (planner estimate)</span>
        <span>~{formatBytes(t.estimated_bytes)} heap</span>
        {t.frozen_xid_age !== null && <span>age(relfrozenxid) {t.frozen_xid_age.toLocaleString("en")}</span>}
        <span>last analyze {t.last_analyze ?? "never"}</span>
      </div>

      <h3 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Columns</h3>
      <div className="mb-6 overflow-hidden rounded-lg border border-border bg-card">
        <table className="w-full text-xs">
          <thead className="bg-muted/60 text-left text-muted-foreground">
            <tr>
              <th className="w-10 px-3 py-1.5 font-medium">#</th>
              <th className="px-3 py-1.5 font-medium">name</th>
              <th className="px-3 py-1.5 font-medium">type</th>
              <th className="px-3 py-1.5 font-medium">null</th>
              <th className="px-3 py-1.5 font-medium">default</th>
            </tr>
          </thead>
          <tbody>
            {t.columns.map((c) => (
              <tr key={c.name} className="border-t border-border">
                <td className="px-3 py-1 tabular-nums text-muted-foreground">{c.position}</td>
                <td className="px-3 py-1 font-mono">
                  <span className="inline-flex items-center gap-1">
                    {t.primary_key.includes(c.name) && <KeyRound className="size-3 text-accent" aria-label="primary key" />}
                    {c.name}
                  </span>
                </td>
                <td className="px-3 py-1 font-mono text-muted-foreground">{c.data_type}</td>
                <td className="px-3 py-1">{c.not_null ? "not null" : <span className="text-muted-foreground">nullable</span>}</td>
                <td className="max-w-72 truncate px-3 py-1 font-mono text-muted-foreground" title={c.default_expr ?? ""}>
                  {c.identity ? `identity (${c.identity === "a" ? "always" : "by default"})` : c.generated ? "generated" : c.default_expr ?? ""}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <h3 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Foreign keys</h3>
      {t.foreign_keys.length === 0 ? (
        <p className="mb-6 text-muted-foreground">None declared. (Undeclared relationships are not inferred in this phase.)</p>
      ) : (
        <ul className="mb-6 space-y-1.5">
          {t.foreign_keys.map((f) => (
            <li
              key={f.name}
              className={cn(
                "flex flex-wrap items-center gap-2 rounded-md border bg-card px-3 py-2",
                f.has_supporting_index ? "border-border" : "border-dashed border-warn/70",
              )}
            >
              <LinkIcon className="size-3.5 text-muted-foreground" />
              <span className="font-mono text-xs">
                ({f.columns.join(", ")}) → {f.ref_schema}.{f.ref_table}({f.ref_columns.join(", ")})
              </span>
              <span className="text-[11px] text-muted-foreground">{f.name}</span>
              {!f.validated && (
                <Badge tone="warn" title="Added NOT VALID: existing rows were never checked, so orphans may exist">
                  not valid
                </Badge>
              )}
              {!f.has_supporting_index && (
                <Badge tone="warn" title="Child lookups would scan the whole table; Séance will skip them">
                  no index
                </Badge>
              )}
            </li>
          ))}
        </ul>
      )}

      <h3 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Indexes</h3>
      <ul className="mb-6 space-y-1">
        {t.indexes.map((ix) => (
          <li key={ix.name} className="flex flex-wrap items-center gap-2 font-mono text-xs">
            <span>{ix.name}</span>
            <span className="text-muted-foreground">({ix.key_columns.join(", ")})</span>
            {ix.primary && <Badge>primary</Badge>}
            {ix.unique && !ix.primary && <Badge>unique</Badge>}
            {ix.partial && <Badge>partial</Badge>}
            {!ix.valid && <Badge tone="bad">invalid</Badge>}
          </li>
        ))}
        {t.indexes.length === 0 && <li className="text-muted-foreground">None.</li>}
      </ul>
    </div>
  );
}
