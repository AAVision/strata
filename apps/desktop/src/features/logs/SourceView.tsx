import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { AlertTriangle, CheckCircle2, KeyRound, Link2, Loader2, Play, Radio, ShieldCheck, Square, Trash2 } from "lucide-react";
import { LinksPanel, type LinkTarget } from "@/features/evidence/ResultView";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, inputClass } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { errorMessage } from "@/lib/api";
import {
  logsApi,
  newId,
  type Analysis,
  type Level,
  type LogGroupInfo,
  type Page,
  type PageFilter,
  type QueryView,
  type SourceView as Source,
  type Validation,
} from "@/lib/logsApi";
import { formatDuration, formatTs, fromLocalInput, PRESETS, toLocalInput } from "@/lib/time";
import { cn } from "@/lib/utils";
import { Histogram } from "./bits";
import { EventsPanel } from "./EventsPanel";
import { GroupPicker } from "./GroupPicker";
import { IncidentsPanel } from "./IncidentsPanel";
import { InsightsPanel } from "./InsightsPanel";
import { PatternsPanel } from "./PatternsPanel";
import { UpdateKeysDialog } from "./UpdateKeysDialog";

interface Result {
  resultId: string;
  analysis: Analysis;
  page: Page;
  total: number;
  meta: Pick<QueryView, "completeness" | "memory_capped" | "stats" | "warnings"> | null;
}

const FOLLOW_INTERVAL_MS = 5000;
/** Errors that usually mean pasted keys are missing, wrong or expired. */
const CREDENTIAL_ERROR = /expired|access keys|security token|signature|credential|UnrecognizedClient|InvalidClientTokenId/i;

export function SourceView({
  source,
  mock,
  onDeleted,
  targets,
}: {
  source: Source;
  mock: string | null;
  onDeleted: () => void;
  /** Open database sessions the ids can be linked against. */
  targets: LinkTarget[];
}) {
  const [groups, setGroups] = useState<LogGroupInfo[]>([]);
  const [preset, setPreset] = useState<number | null>(3_600_000);
  const [customStart, setCustomStart] = useState(() => toLocalInput(Date.now() - 3_600_000));
  const [customEnd, setCustomEnd] = useState(() => toLocalInput(Date.now()));
  const [pattern, setPattern] = useState("");
  const [minLevel, setMinLevel] = useState<Level | "">("");
  const [maxEvents, setMaxEvents] = useState(10_000);
  const [running, setRunning] = useState<string | null>(null);
  const [progress, setProgress] = useState(0);
  const [result, setResult] = useState<Result | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState("incidents");
  const [filter, setFilter] = useState<PageFilter>({});
  const [version, setVersion] = useState(0);
  const [validation, setValidation] = useState<Validation | "loading" | null>(null);
  const [following, setFollowing] = useState<string | null>(null);
  const [followInfo, setFollowInfo] = useState<{ at: number; added: number; gaps: string[] } | null>(null);
  const [range, setRange] = useState<{ start: number; end: number }>({ start: Date.now() - 3_600_000, end: Date.now() });
  const [insightsOnly, setInsightsOnly] = useState(false);
  const resultRef = useRef<string | null>(null);

  // Progress events from the backend while a query streams in.
  useEffect(() => {
    const un = listen<{ query_id: string; events: number }>("cw-progress", (e) => {
      if (e.payload.query_id === running) setProgress(e.payload.events);
    });
    return () => {
      void un.then((f) => f());
    };
  }, [running]);

  // Release the in-memory result when leaving.
  useEffect(
    () => () => {
      if (resultRef.current) void logsApi.release(resultRef.current);
    },
    [],
  );

  const currentRange = useCallback((): { start: number; end: number } | null => {
    if (preset !== null) {
      const end = Date.now();
      return { start: end - preset, end };
    }
    const s = fromLocalInput(customStart);
    const e = fromLocalInput(customEnd);
    if (s === null || e === null || e <= s) return null;
    return { start: s, end: e };
  }, [preset, customStart, customEnd]);

  async function run(override?: { start: number; end: number }) {
    const r = override ?? currentRange();
    if (!r) return setError("Invalid time range");
    if (groups.length === 0) return setError("Select at least one log group");
    stopFollow();
    const id = newId();
    setRunning(id);
    setProgress(0);
    setError(null);
    setRange(r);
    try {
      const q = await logsApi.query({
        query_id: id,
        source: source.name,
        groups: groups.map((g) => g.name),
        start_ms: r.start,
        end_ms: r.end,
        pattern: pattern.trim() || null,
        min_level: minLevel || null,
        text: null,
        max_events: maxEvents,
      });
      if (resultRef.current) void logsApi.release(resultRef.current);
      resultRef.current = q.result_id;
      setResult({ resultId: q.result_id, analysis: q.analysis, page: q.page, total: q.total, meta: q });
      setFilter({});
      setVersion((v) => v + 1);
      setTab(q.analysis.incidents.length > 0 ? "incidents" : "events");
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setRunning(null);
    }
  }

  function stopFollow() {
    setFollowing((f) => {
      if (f) void logsApi.followStop(f);
      return null;
    });
  }

  async function startFollow() {
    if (groups.length === 0) return setError("Select at least one log group");
    const id = newId();
    setError(null);
    try {
      await logsApi.followStart({ follow_id: id, source: source.name, groups: groups.map((g) => g.name), pattern: pattern.trim() || null, lookback_ms: 5 * 60_000 });
      if (resultRef.current) void logsApi.release(resultRef.current);
      resultRef.current = id;
      setFollowing(id);
      setFollowInfo(null);
      setFilter({});
      setTab("events");
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  // Poll while following.
  useEffect(() => {
    if (!following) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout>;
    const tick = async () => {
      try {
        const f = await logsApi.followPoll(following);
        if (!alive) return;
        setResult({ resultId: f.result_id, analysis: f.analysis, page: f.page, total: f.total, meta: null });
        setRange({ start: f.analysis.histogram[0]?.start_ms ?? Date.now() - 300_000, end: Date.now() });
        setFollowInfo({ at: Date.now(), added: f.new_events, gaps: f.possible_gaps });
        setVersion((v) => v + 1);
      } catch (e) {
        if (alive) setError(errorMessage(e));
      }
      if (alive) timer = setTimeout(tick, FOLLOW_INTERVAL_MS);
    };
    void tick();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [following]);

  useEffect(() => () => stopFollow(), []);

  const [keysOpen, setKeysOpen] = useState(false);
  const pasted = source.credentials === "pasted_keys";

  async function validate() {
    setValidation("loading");
    try {
      setValidation(await logsApi.validate(source.name));
    } catch (e) {
      setError(errorMessage(e));
      setValidation(null);
    }
  }

  const showEvents = (f: PageFilter) => {
    setFilter(f);
    setTab("events");
  };

  const a = result?.analysis;
  const meta = result?.meta;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="flex items-center gap-3 border-b border-border px-4 py-2">
        <div className="shrink-0">
          <div className="font-medium">{source.name}</div>
          <div className="whitespace-nowrap font-mono text-[11px] text-muted-foreground">
            {pasted ? "pasted access keys" : (source.profile ?? "default credentials")} · {source.region}
            {source.role_arn ? ` · assumes ${source.role_arn.split("/").pop()}` : ""}
          </div>
        </div>
        <Badge tone="ok" className="shrink-0 whitespace-nowrap">
          read-only
        </Badge>
        {mock && (
          <Badge tone="warn" className="shrink-0 whitespace-nowrap" title={`STRATA_CW_ENDPOINT=${mock}`}>
            mock endpoint · synthetic data
          </Badge>
        )}
        <div className="min-w-0 flex-1" />
        {validation && validation !== "loading" && (
          <span className={cn("min-w-0 max-w-md truncate text-xs", validation.can_list_log_groups ? "text-ok" : "text-bad")}>
            {validation.identity ? `${validation.identity.arn}` : validation.identity_error}
            {!validation.can_list_log_groups && ` · ${validation.list_error}`}
          </span>
        )}
        {pasted && (
          <Button variant="outline" size="sm" onClick={() => setKeysOpen(true)}>
            <KeyRound /> Update keys
          </Button>
        )}
        <Button variant="outline" size="sm" onClick={validate} disabled={validation === "loading"}>
          {validation === "loading" ? <Loader2 className="animate-spin" /> : validation?.can_list_log_groups ? <CheckCircle2 /> : <ShieldCheck />}
          Check access
        </Button>
        <Button
          variant="ghost"
          size="sm"
          onClick={async () => {
            await logsApi.deleteSource(source.name).catch(() => undefined);
            onDeleted();
          }}
          aria-label="Delete source"
        >
          <Trash2 />
        </Button>
      </header>
      {pasted && (
        <UpdateKeysDialog
          source={source.name}
          open={keysOpen}
          onOpenChange={setKeysOpen}
          onUpdated={() => {
            setError(null);
            void validate();
          }}
        />
      )}

      <div className="flex min-h-0 flex-1">
        <aside className="w-72 shrink-0 border-r border-border">
          <GroupPicker source={source.name} selected={groups} onChange={setGroups} />
        </aside>

        <section className="flex min-w-0 flex-1 flex-col">
          {/* Query bar */}
          <div className="space-y-2 border-b border-border p-3">
            <div className="flex flex-wrap items-center gap-2">
              <div className="inline-flex rounded-md border border-border bg-muted p-0.5">
                {PRESETS.map((p) => (
                  <button
                    key={p.label}
                    onClick={() => setPreset(p.ms)}
                    className={cn("h-6 rounded px-2 text-xs", preset === p.ms ? "bg-card shadow-sm" : "text-muted-foreground hover:text-foreground")}
                  >
                    {p.label}
                  </button>
                ))}
                <button
                  onClick={() => setPreset(null)}
                  className={cn("h-6 rounded px-2 text-xs", preset === null ? "bg-card shadow-sm" : "text-muted-foreground hover:text-foreground")}
                >
                  custom
                </button>
              </div>
              {preset === null && (
                <>
                  <input type="datetime-local" className={cn(inputClass, "h-7 w-48 text-xs")} value={customStart} onChange={(e) => setCustomStart(e.target.value)} />
                  <span className="text-muted-foreground">→</span>
                  <input type="datetime-local" className={cn(inputClass, "h-7 w-48 text-xs")} value={customEnd} onChange={(e) => setCustomEnd(e.target.value)} />
                </>
              )}
              <select className={cn(inputClass, "h-7 w-28 text-xs")} value={minLevel} onChange={(e) => setMinLevel(e.target.value as Level | "")} aria-label="Minimum level">
                <option value="">any level</option>
                <option value="warn">warn +</option>
                <option value="error">error +</option>
              </select>
              <select className={cn(inputClass, "h-7 w-28 text-xs")} value={maxEvents} onChange={(e) => setMaxEvents(Number(e.target.value))} aria-label="Max events">
                {[1000, 10_000, 50_000].map((n) => (
                  <option key={n} value={n}>
                    max {n.toLocaleString("en")}
                  </option>
                ))}
              </select>
            </div>
            <div className="flex items-center gap-2">
              <Input
                value={pattern}
                onChange={(e) => setPattern(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && !running && void run()}
                placeholder='CloudWatch filter pattern, e.g.  ?ERROR ?Exception   or   { $.level = "error" }'
                className="h-8 font-mono text-xs"
                spellCheck={false}
              />
              {running ? (
                <Button variant="outline" onClick={() => logsApi.cancel(running)}>
                  <Square /> Cancel
                </Button>
              ) : (
                <Button onClick={() => void run()} disabled={groups.length === 0 || following !== null}>
                  <Play /> Run
                </Button>
              )}
              <Button
                variant={following ? "default" : "outline"}
                onClick={() => (following ? stopFollow() : void startFollow())}
                disabled={groups.length === 0 || running !== null}
                title="Poll every 5 s with a 5-minute overlap; late events are picked up, duplicates removed"
              >
                <Radio className={following ? "animate-pulse" : ""} /> {following ? "Following" : "Follow"}
              </Button>
            </div>
          </div>

          {error && (
            <div className="flex items-start gap-2 border-b border-bad/30 bg-bad/5 px-4 py-2 text-xs text-bad">
              <AlertTriangle className="mt-0.5 size-3.5 shrink-0" /> <span className="flex-1">{error}</span>
              {pasted && CREDENTIAL_ERROR.test(error) && (
                <button className="font-medium underline" onClick={() => setKeysOpen(true)}>
                  Update keys
                </button>
              )}
              <button onClick={() => setError(null)}>✕</button>
            </div>
          )}

          {running && (
            <div className="flex items-center gap-2 px-4 py-3 text-muted-foreground">
              <Loader2 className="size-4 animate-spin" /> Fetching events… {progress > 0 && `${progress.toLocaleString("en")} so far`}
            </div>
          )}

          {!result && !running && insightsOnly && (
            <div className="min-h-0 flex-1">
              <InsightsPanel source={source.name} groups={groups} startMs={currentRange()?.start ?? range.start} endMs={currentRange()?.end ?? range.end} />
            </div>
          )}

          {!result && !running && !insightsOnly && (
            <div className="flex flex-1 items-center justify-center p-8 text-center text-muted-foreground">
              <div className="max-w-md space-y-3">
                <p>
                  Pick log groups on the left, a time range and an optional filter pattern, then <b>Run</b>. Errors are grouped
                  into incidents, other messages into patterns, and request/trace ids become clickable pivots.
                </p>
                <Button variant="outline" size="sm" onClick={() => setInsightsOnly(true)} disabled={groups.length === 0}>
                  Or open Logs Insights (billed, estimate first)
                </Button>
              </div>
            </div>
          )}

          {result && a && (
            <>
              <div className="border-b border-border px-4 pt-2">
                <div className="mb-1 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
                  <span>
                    <b>{result.total.toLocaleString("en")}</b> events
                  </span>
                  <span className="text-bad">
                    <b>{a.error_events.toLocaleString("en")}</b> errors in <b>{a.incidents.length}</b> incident(s)
                  </span>
                  <span className="text-muted-foreground">{a.patterns.length} patterns</span>
                  {meta && (
                    <>
                      {meta.completeness.kind === "complete" ? (
                        <Badge tone="ok">complete</Badge>
                      ) : meta.completeness.kind === "truncated" ? (
                        <Badge tone="warn" title="A limit stopped the query; narrow the range or raise max events">
                          truncated: {meta.completeness.limit}
                        </Badge>
                      ) : (
                        <Badge tone="warn">cancelled</Badge>
                      )}
                      {meta.memory_capped && <Badge tone="warn">memory cap reached</Badge>}
                      <span className="text-muted-foreground">
                        {meta.stats.api_calls} API calls · {formatDuration(meta.stats.elapsed_ms)}
                      </span>
                    </>
                  )}
                  {following && followInfo && (
                    <span className="text-muted-foreground">
                      following · last poll {formatTs(followInfo.at)} · +{followInfo.added} new
                    </span>
                  )}
                  <span className="ml-auto font-mono text-[10px] text-muted-foreground">
                    {formatTs(range.start)} → {formatTs(range.end)}
                  </span>
                </div>
                <Histogram
                  buckets={a.histogram}
                  bucketMs={a.bucket_ms}
                  onZoom={
                    following
                      ? undefined
                      : (s, e) => {
                          setPreset(null);
                          setCustomStart(toLocalInput(s));
                          setCustomEnd(toLocalInput(e + 60_000));
                          void run({ start: s, end: e });
                        }
                  }
                />
                {(meta?.warnings.length ?? 0) > 0 && <p className="pb-1 text-[11px] text-warn">{meta?.warnings.join(" · ")}</p>}
                {followInfo && followInfo.gaps.length > 0 && <p className="pb-1 text-[11px] text-warn">Possible gaps: {followInfo.gaps.join(" · ")}</p>}
              </div>

              <Tabs value={tab} onValueChange={setTab} className="flex min-h-0 flex-1 flex-col">
                <TabsList className="border-b border-border px-2">
                  <TabsTrigger value="incidents">Incidents ({a.incidents.length})</TabsTrigger>
                  <TabsTrigger value="events">Events</TabsTrigger>
                  <TabsTrigger value="patterns">Patterns ({a.patterns.length})</TabsTrigger>
                  <TabsTrigger value="insights">Logs Insights</TabsTrigger>
                  <TabsTrigger value="links">
                    <span className="inline-flex items-center gap-1.5">
                      <Link2 className="size-3.5" /> Database links
                    </span>
                  </TabsTrigger>
                </TabsList>
                <TabsContent value="incidents">
                  <IncidentsPanel
                    analysis={a}
                    onShowEvents={(id) => showEvents({ incident: id })}
                    onPivotId={(v) => showEvents({ id_value: v, oldest_first: true })}
                  />
                </TabsContent>
                <TabsContent value="events">
                  <EventsPanel resultId={result.resultId} filter={filter} initial={result.page} version={version} onFilter={setFilter} />
                </TabsContent>
                <TabsContent value="patterns">
                  <PatternsPanel analysis={a} onShowEvents={(id) => showEvents({ pattern: id })} />
                </TabsContent>
                <TabsContent value="insights">
                  <InsightsPanel source={source.name} groups={groups} startMs={range.start} endMs={range.end} />
                </TabsContent>
                <TabsContent value="links">
                  <LinksPanel key={result.resultId} q={{ result_id: result.resultId }} sourceLabel={source.name} targets={targets} />
                </TabsContent>
              </Tabs>
            </>
          )}

        </section>
      </div>
    </div>
  );
}
