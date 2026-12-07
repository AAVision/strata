import { useState } from "react";
import { Database, Link2, Loader2 } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/page";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ClaimList } from "@/components/ClaimList";
import { CorrelationFlow } from "@/features/graph/lazy";
import { EventsPanel } from "@/features/logs/EventsPanel";
import { IncidentsPanel } from "@/features/logs/IncidentsPanel";
import { PatternsPanel } from "@/features/logs/PatternsPanel";
import { VolumeChart } from "@/features/logs/VolumeChart";
import { errorMessage } from "@/lib/api";
import type { CorrelationView } from "@/lib/evidenceApi";
import type { PageFilter, QueryView } from "@/lib/logsApi";
import { formatDuration } from "@/lib/time";

/** A database the result can be linked against: a live session, or the demo fixture. */
export interface LinkTarget {
  label: string;
  run: (resultId: string) => Promise<CorrelationView>;
}

function Stat({ label, value, tone }: { label: string; value: React.ReactNode; tone?: "bad" | "warn" | "ok" }) {
  return (
    <div className="min-w-24">
      <div className="text-[10px] uppercase tracking-wide text-muted-foreground">{label}</div>
      <div className={tone === "bad" ? "text-bad" : tone === "warn" ? "text-warn" : tone === "ok" ? "text-ok" : ""}>
        <span className="text-base font-semibold tabular-nums">{value}</span>
      </div>
    </div>
  );
}

/** Why ids did or did not link: the table chosen for each id kind, the kinds with no table, and failed lookups. */
function MappingDiagnostics({ view }: { view: CorrelationView }) {
  const unmapped = Object.entries(view.unmapped).sort((a, b) => b[1] - a[1]);
  const errors = view.errors ?? [];
  const nothing = view.mappings.length === 0 && unmapped.length === 0;
  return (
    <Card className="space-y-3 p-3 text-xs">
      {nothing ? (
        <p className="text-warn">
          No entity ids were found in these events. Strata looks for keys ending in <span className="font-mono">_id</span>,{" "}
          <span className="font-mono">Id</span>, <span className="font-mono">ID</span> or <span className="font-mono">_uuid</span> (
          <span className="font-mono">order_id</span>, <span className="font-mono">customerID</span>,{" "}
          <span className="font-mono">orderItemId</span>), objects such as <span className="font-mono">{"{\"order\": {\"id\": 5}}"}</span>, and{" "}
          <span className="font-mono">order_id=5</span> in message text. Request, trace and span ids are not rows.
        </p>
      ) : (
        <>
          {view.mappings.length > 0 && (
            <div>
              <div className="mb-1 font-semibold text-muted-foreground">Id kinds mapped to tables (INFERRED)</div>
              <table className="w-full">
                <tbody>
                  {view.mappings.map((m) => (
                    <tr key={`${m.entity}-${m.table}-${m.column}`} className="border-t border-border/60">
                      <td className="py-0.5 pr-3 font-mono">{m.entity}</td>
                      <td className="py-0.5 pr-3 font-mono">
                        {m.table}.{m.column}
                      </td>
                      <td className="py-0.5 pr-3 text-muted-foreground">{m.data_type}</td>
                      <td className="py-0.5 text-muted-foreground">by {m.how}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {unmapped.length > 0 && (
            <div>
              <div className="mb-1 font-semibold text-muted-foreground">Id kinds with no matching table</div>
              <div className="flex flex-wrap gap-1.5">
                {unmapped.slice(0, 40).map(([e, n]) => (
                  <span key={e} className="rounded border border-border px-1.5 py-0.5 font-mono">
                    {e} <span className="text-muted-foreground">×{n.toLocaleString("en")}</span>
                  </span>
                ))}
              </div>
              <p className="mt-1 text-muted-foreground">
                Matched by a foreign key column with that name (<span className="font-mono">buyer_id → accounts</span>) or a table named
                after it (<span className="font-mono">order → orders</span>). Tables need a single-column primary key or unique column.
              </p>
            </div>
          )}
          {view.type_mismatch > 0 && (
            <p className="text-warn">
              {view.type_mismatch.toLocaleString("en")} id value(s) did not fit the key column's type (for example text in a bigint key)
              and were skipped.
            </p>
          )}
        </>
      )}
      {errors.length > 0 && (
        <div className="text-bad">
          <div className="mb-1 font-semibold">Lookups that failed (those ids are left out, not counted as absent)</div>
          {errors.map((e) => (
            <div key={e} className="font-mono">
              {e}
            </div>
          ))}
        </div>
      )}
    </Card>
  );
}

export function LinksPanel({ q, sourceLabel, targets }: { q: { result_id: string }; sourceLabel: string; targets: LinkTarget[] }) {
  const [target, setTarget] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [view, setView] = useState<CorrelationView | null>(null);
  const t = targets[target];

  async function run() {
    if (!t) return;
    setBusy(true);
    setError(null);
    try {
      setView(await t.run(q.result_id));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  if (targets.length === 0) {
    return (
      <div className="p-6 text-muted-foreground">
        <p className="max-w-lg">
          Connect to a database (Databases in the left rail) to check whether the ids in these logs exist as rows. Ids such as{" "}
          <span className="font-mono">order_id</span> or <span className="font-mono">customerID</span> are mapped to a table through
          foreign keys or table names; every lookup is a read-only query on a primary key or unique index.
        </p>
      </div>
    );
  }

  return (
    <div className="h-full space-y-4 overflow-auto p-4">
      <div className="flex flex-wrap items-center gap-2">
        <Database className="size-4 text-accent" />
        <span>Check the ids in these events against</span>
        {targets.length > 1 ? (
          <select className="h-7 rounded-md border border-border bg-card px-2 text-xs" value={target} onChange={(e) => setTarget(Number(e.target.value))}>
            {targets.map((x, i) => (
              <option key={x.label} value={i}>
                {x.label}
              </option>
            ))}
          </select>
        ) : (
          <span className="font-medium">{t?.label}</span>
        )}
        <Button size="sm" onClick={() => void run()} disabled={busy}>
          {busy ? <Loader2 className="animate-spin" /> : <Link2 />} Link to database
        </Button>
      </div>
      {error && <div className="rounded-md border border-bad/40 bg-bad/5 px-3 py-2 text-xs text-bad">{error}</div>}
      {view && (
        <>
          <div className="flex flex-wrap gap-6">
            <Stat label="links" value={view.links_total.toLocaleString("en")} />
            <Stat label="rows exist" value={view.links_existing.toLocaleString("en")} tone="ok" />
            <Stat label="rows absent" value={view.links_missing.toLocaleString("en")} tone={view.links_missing > 0 ? "bad" : undefined} />
            <Stat label="logged before row" value={view.before_row.toLocaleString("en")} tone={view.before_row > 0 ? "warn" : undefined} />
            <Stat label="weak ids" value={view.weak.toLocaleString("en")} tone={view.weak > 0 ? "warn" : undefined} />
            <Stat label="lookups" value={view.lookups.toLocaleString("en")} />
            {view.truncated && <Badge tone="warn">truncated</Badge>}
          </div>
          <MappingDiagnostics view={view} />
          {view.links_total > 0 && <CorrelationFlow view={view} sources={[sourceLabel]} />}
          <p className="text-[11px] text-muted-foreground">
            Blue: the evidence source. Dashed purple: an id kind, mapped to a table (INFERRED). Red edge labels: ids whose row is
            not in the table. Counts on the table nodes come from the sample below.
          </p>
          <Card className="overflow-hidden">
            <table className="w-full text-xs">
              <thead className="bg-muted/60 text-left text-muted-foreground">
                <tr>
                  <th className="px-3 py-1.5 font-medium">event time</th>
                  <th className="px-3 py-1.5 font-medium">table</th>
                  <th className="px-3 py-1.5 font-medium">key</th>
                  <th className="px-3 py-1.5 font-medium">via</th>
                  <th className="px-3 py-1.5 font-medium">row</th>
                </tr>
              </thead>
              <tbody>
                {view.sample.slice(0, 200).map((l) => (
                  <tr key={`${l.event_id}-${l.table}-${l.key}`} className="border-t border-border">
                    <td className="px-3 py-1 font-mono text-muted-foreground">{new Date(l.event_ts_ms).toISOString().replace("T", " ").slice(0, 19)}</td>
                    <td className="px-3 py-1 font-mono">{l.table}</td>
                    <td className="px-3 py-1 font-mono">{l.key}</td>
                    <td className="px-3 py-1 text-muted-foreground">
                      {l.via}
                      {l.weak && <span className="text-warn"> · weak</span>}
                    </td>
                    <td className="px-3 py-1">
                      {l.exists ? (
                        <span className="text-ok">exists{l.before_row && <span className="text-warn"> · logged before creation</span>}</span>
                      ) : (
                        <span className="text-bad">absent</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </Card>
          <div>
            <h3 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Claims</h3>
            <ClaimList claims={view.claims} />
          </div>
        </>
      )}
    </div>
  );
}

/** Summary, d3 volume chart and Incidents / Events / Patterns / Database links for one result set. */
export function ResultView({
  q,
  sourceLabel,
  targets,
  onZoom,
}: {
  q: QueryView;
  sourceLabel: string;
  targets: LinkTarget[];
  onZoom?: (start: number, end: number) => void;
}) {
  const a = q.analysis;
  const [tab, setTab] = useState(a.incidents.length > 0 ? "incidents" : "events");
  const [filter, setFilter] = useState<PageFilter>({});
  const [version, setVersion] = useState(0);
  const showEvents = (f: PageFilter) => {
    setFilter(f);
    setVersion((v) => v + 1);
    setTab("events");
  };
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="border-b border-border px-4 pt-3">
        <div className="mb-2 flex flex-wrap items-end gap-6">
          <Stat label="events" value={q.total.toLocaleString("en")} />
          <Stat label="errors" value={a.error_events.toLocaleString("en")} tone={a.error_events > 0 ? "bad" : undefined} />
          <Stat label="incidents" value={a.incidents.length} />
          <Stat label="patterns" value={a.patterns.length} />
          <div className="ml-auto flex flex-wrap items-center gap-2 text-[11px] text-muted-foreground">
            {q.completeness.kind === "complete" ? (
              <Badge tone="ok">complete</Badge>
            ) : q.completeness.kind === "truncated" ? (
              <Badge tone="warn" title="A limit stopped the query; narrow the range or raise max events">
                truncated: {q.completeness.limit}
              </Badge>
            ) : (
              <Badge tone="warn">cancelled</Badge>
            )}
            {q.memory_capped && <Badge tone="warn">memory cap reached</Badge>}
            <span>
              {q.stats.api_calls} calls · {formatDuration(q.stats.elapsed_ms)}
            </span>
          </div>
        </div>
        <VolumeChart buckets={a.histogram} bucketMs={a.bucket_ms} onZoom={onZoom} />
        {q.warnings.length > 0 && <p className="pb-1 text-[11px] text-warn">{q.warnings.join(" · ")}</p>}
      </div>
      <Tabs value={tab} onValueChange={setTab} className="flex min-h-0 flex-1 flex-col">
        <TabsList className="border-b border-border px-2">
          <TabsTrigger value="incidents">Incidents ({a.incidents.length})</TabsTrigger>
          <TabsTrigger value="events">Events</TabsTrigger>
          <TabsTrigger value="patterns">Patterns ({a.patterns.length})</TabsTrigger>
          <TabsTrigger value="links">
            <span className="inline-flex items-center gap-1.5">
              <Link2 className="size-3.5" /> Database links
            </span>
          </TabsTrigger>
        </TabsList>
        <TabsContent value="incidents">
          <IncidentsPanel analysis={a} onShowEvents={(id) => showEvents({ incident: id })} onPivotId={(v) => showEvents({ id_value: v, oldest_first: true })} />
        </TabsContent>
        <TabsContent value="events">
          <EventsPanel resultId={q.result_id} filter={filter} initial={q.page} version={version} onFilter={setFilter} />
        </TabsContent>
        <TabsContent value="patterns">
          <PatternsPanel analysis={a} onShowEvents={(id) => showEvents({ pattern: id })} />
        </TabsContent>
        <TabsContent value="links">
          <LinksPanel q={q} sourceLabel={sourceLabel} targets={targets} />
        </TabsContent>
      </Tabs>
    </div>
  );
}
