import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { KeyRound, Link as LinkIcon, List, Loader2, Network, RefreshCw, Search, TableProperties, X } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ClaimList } from "@/components/ClaimList";
import { Segmented } from "@/components/ui/page";
import { ResizablePanel } from "@/components/ui/split";
import { SchemaMap } from "@/features/graph/lazy";
import type { SchemaView, Table } from "@/lib/api";
import { useCommand } from "@/lib/useCommand";
import { cn, formatBytes, formatRows, matchesFilter } from "@/lib/utils";
import { useVirtualRows } from "@/lib/virtual";

const ROW_H = 40;

type ViewMode = "list" | "map";

function loadMode(): ViewMode {
  try {
    return localStorage.getItem("strata.schema.view") === "map" ? "map" : "list";
  } catch {
    return "list";
  }
}

/**
 * Tables, columns, keys and indexes. `load` must be stable (useCallback or a
 * module-level function): a live session's discovery, or the demo snapshot.
 */
export function SchemaPanel({ load: run }: { load: () => Promise<SchemaView> }) {
  const { data: view, error, loading, reload: load } = useCommand(run);
  const [mode, setModeState] = useState<ViewMode>(loadMode);
  const setMode = useCallback((m: ViewMode) => {
    setModeState(m);
    try {
      localStorage.setItem("strata.schema.view", m);
    } catch {
      /* storage unavailable */
    }
  }, []);
  const [mapPick, setMapPick] = useState<string | null>(null);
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
    if (mode === "map") return;
    const onKey = (e: KeyboardEvent) => {
      // Inactive sessions stay mounted but hidden; leave their keys alone.
      if (listRef.current?.offsetParent == null) return;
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
  }, [tables, selected, mode]);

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

  const toggle = (
    <Segmented<ViewMode>
      value={mode}
      onChange={setMode}
      size="xs"
      options={[
        { value: "list", label: <><List className="size-3" /> List</>, title: "Searchable table list with details" },
        { value: "map", label: <><Network className="size-3" /> Map</>, title: "Entity–relationship map of foreign keys" },
      ]}
    />
  );

  if (mode === "map") {
    const mapTable = mapPick ? (snap.tables.find((t) => `${t.schema}.${t.name}` === mapPick) ?? null) : null;
    const mapClaims = mapTable ? view.claims.filter((c) => c.subject.schema === mapTable.schema && c.subject.table === mapTable.name) : [];
    return (
      <div className="flex h-full min-h-0 flex-col">
        <div className="flex flex-wrap items-center gap-3 border-b border-border px-3 py-2">
          {toggle}
          <div className="relative w-64">
            <Search className="pointer-events-none absolute left-2.5 top-2 size-3.5 text-muted-foreground" />
            <Input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Highlight tables" className="h-7 pl-8 text-xs" spellCheck={false} />
          </div>
          <span className="text-[11px] text-muted-foreground">
            {snap.tables.length.toLocaleString("en")} tables · {snap.tables.reduce((n, t) => n + t.foreign_keys.length, 0).toLocaleString("en")} foreign keys · click a table to
            focus its neighbours
          </span>
        </div>
        <div className="flex min-h-0 flex-1">
          <div className="min-w-0 flex-1">
            <SchemaMap tables={snap.tables} selected={mapPick} onSelect={setMapPick} filter={filter} />
          </div>
          {mapTable && (
            <ResizablePanel storageKey="schema-map-detail" side="right" initial={420} min={320} max={760} className="border-l border-border bg-background">
              <div className="h-full overflow-auto">
                <div className="flex justify-end px-3 pt-2">
                  <button className="rounded p-1 text-muted-foreground hover:bg-muted hover:text-foreground" onClick={() => setMapPick(null)} aria-label="Close details">
                    <X className="size-3.5" />
                  </button>
                </div>
                <TableDetail table={mapTable} />
                <div className="px-6 pb-8">
                  <h3 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Claims about this table</h3>
                  <ClaimList claims={mapClaims} />
                </div>
              </div>
            </ResizablePanel>
          )}
        </div>
      </div>
    );
  }

  return (
    <div className="flex h-full min-h-0">
      <ResizablePanel storageKey="schema-list" side="left" initial={340} min={240} max={720} className="flex flex-col border-r border-border">
        <div className="space-y-2 border-b border-border p-3">
          {toggle}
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
                      title={`${t.schema}.${t.name}`}
                      className={cn(
                        "flex w-full flex-col justify-center px-3 text-left",
                        t.oid === selected ? "bg-accent/12" : "hover:bg-muted",
                      )}
                    >
                      <span className="flex items-center gap-2 text-[10px] leading-tight text-muted-foreground">
                        <span className="min-w-0 flex-1 truncate">{t.schema}</span>
                        {unindexed > 0 && <span className="size-1.5 shrink-0 rounded-full bg-warn" title={`${unindexed} FK without index`} />}
                        <span className="shrink-0 tabular-nums">{formatRows(t.row_estimate)} rows</span>
                      </span>
                      <TableName name={t.name} className="font-mono text-xs leading-tight" />
                    </button>
                  );
                })}
              </div>
            </div>
          )}
        </div>
      </ResizablePanel>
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

/**
 * A table name that never hides its ending: when it is too long for the row,
 * the middle is cut ("customer_subscr…_history_2024"), since names that share
 * a prefix usually differ at the end.
 */
export function TableName({ name, className }: { name: string; className?: string }) {
  const tail = name.length > 18 ? name.slice(-10) : "";
  const head = tail ? name.slice(0, -10) : name;
  return (
    <span className={cn("flex min-w-0", className)}>
      <span className="truncate">{head}</span>
      {tail && <span className="shrink-0 whitespace-pre">{tail}</span>}
    </span>
  );
}

function TableDetail({ table: t }: { table: Table }) {
  return (
    <div className="p-6">
      <div className="mb-1 flex items-center gap-2">
        <TableProperties className="size-4 text-accent" />
        <h2 className="min-w-0 font-mono text-base font-semibold [overflow-wrap:anywhere]">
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
                <td className="whitespace-nowrap px-3 py-1">{c.not_null ? "not null" : <span className="text-muted-foreground">nullable</span>}</td>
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
