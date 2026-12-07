import { useCallback, useState } from "react";
import { Copy, HeartPulse, ScanSearch, Stethoscope } from "lucide-react";
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  CheckCircle2,
  ChevronRight,
  Eye,
  EyeOff,
  FileText,
  Ghost,
  Info,
  Loader2,
  Search,
  XCircle,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Label } from "@/components/ui/input";
import { EmptyState, Segmented } from "@/components/ui/page";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ClaimList } from "@/components/ClaimList";
import { RowGraph } from "@/features/graph/lazy";
import { errorMessage } from "@/lib/api";
import { seanceApi, type Biography, type CheckUp, type FindResult, type Linked } from "@/lib/seanceApi";
import { bioMarkdown, buildStory, healthHeadline, RELIABILITY_TEXT, rowFindings, rowTitle, type RowFinding, type StoryTab, type Tone } from "@/lib/seanceStory";
import { useCommand } from "@/lib/useCommand";
import { cn } from "@/lib/utils";
import { LogSearch } from "./LogSearch";

/** Child rows fetched per table (backend default `max_child_rows`). */
const CHILD_CAP = 50;

const TONE_ICON = { ok: CheckCircle2, warn: AlertTriangle, bad: XCircle, info: Info } as const;
const TONE_CLASS: Record<Tone, string> = { ok: "text-ok", warn: "text-warn", bad: "text-bad", info: "text-muted-foreground" };
const LEVEL_TONE = { bad: "bad", warn: "warn", info: "info" } as const;
const LEVEL_WORD = { bad: "Looks wrong", warn: "Unusual", info: "Good to know" } as const;

function FindingRow({ f, onWhy }: { f: RowFinding; onWhy?: (t: StoryTab) => void }) {
  const Icon = TONE_ICON[LEVEL_TONE[f.level]];
  return (
    <li className="flex items-start gap-2.5 rounded-md border border-border/70 px-3 py-2">
      <Icon className={cn("mt-0.5 size-4 shrink-0", TONE_CLASS[LEVEL_TONE[f.level]])} aria-hidden />
      <div className="min-w-0 flex-1">
        <div className="text-sm">{f.title}</div>
        <div className="text-xs text-muted-foreground">{f.detail}</div>
      </div>
      <span className={cn("shrink-0 text-[10px] font-medium uppercase tracking-wide", TONE_CLASS[LEVEL_TONE[f.level]])}>{LEVEL_WORD[f.level]}</span>
      {f.tab && onWhy && (
        <button className="shrink-0 text-[11px] text-accent hover:underline" onClick={() => onWhy(f.tab!)}>
          see
        </button>
      )}
    </li>
  );
}

/** Rows found by value, grouped by table. */
function FindResults({ r, onOpen }: { r: FindResult; onOpen: (table: string, pk: string[]) => void }) {
  const byTable = new Map<string, typeof r.rows>();
  for (const row of r.rows) byTable.set(row.table, [...(byTable.get(row.table) ?? []), row]);
  return (
    <div className="mt-3 space-y-2 border-t border-border pt-3 text-xs">
      <div className="text-muted-foreground">
        {r.rows.length === 0 ? "No row holds exactly this value" : `${r.rows.length} row${r.rows.length === 1 ? "" : "s"} found`} in {r.columns_searched} indexed
        column{r.columns_searched === 1 ? "" : "s"}.
        {r.skipped > 0 && ` ${r.skipped} column(s) were skipped because searching them would read the whole table.`}
        {r.capped && " Only the first 400 columns were searched."}
        {r.rows.length === 0 && " The search is exact: check upper and lower case, and spaces."}
      </div>
      {[...byTable.entries()].map(([table, rows]) => (
        <div key={table} className="rounded-md border border-border">
          <div className="border-b border-border bg-muted/40 px-3 py-1.5 font-medium">{table.split(".").pop()}</div>
          <ul>
            {rows.map((row) => (
              <li key={`${row.column}-${row.pk.join()}`} className="flex items-center gap-3 border-b border-border/50 px-3 py-1.5 last:border-0">
                <span className="text-muted-foreground">{row.is_key ? "its key" : `in ${row.column}`}</span>
                <span className="font-mono">{row.pk.join(", ")}</span>
                <button className="ml-auto inline-flex items-center gap-1 rounded border border-border px-2 py-0.5 hover:bg-muted" onClick={() => onOpen(table, row.pk)}>
                  Open <ArrowRight className="size-3" />
                </button>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </div>
  );
}

interface Visit {
  table: string;
  pk: string[];
}

function Card({ title, hint, children, className }: { title?: string; hint?: React.ReactNode; children: React.ReactNode; className?: string }) {
  return (
    <section className={cn("rounded-lg border border-border bg-card p-4", className)}>
      {title && <h3 className="text-sm font-semibold">{title}</h3>}
      {hint && <p className="mb-3 mt-0.5 text-xs text-muted-foreground">{hint}</p>}
      {!hint && title && <div className="mb-2" />}
      {children}
    </section>
  );
}

const RELATION_WORDS: Record<Linked["relation"], string> = {
  parent: "belongs to",
  implicit_parent: "belongs to (guessed)",
  child: "has",
  implicit_child: "has (guessed)",
};

/** Séance: everything the database (and open logs) can tell about one row, in plain language first. */
export function SeancePanel({ sessionId }: { sessionId: string }) {
  const loadTables = useCallback(() => seanceApi.tables(sessionId), [sessionId]);
  const tables = useCommand(loadTables);
  const [tableQuery, setTableQuery] = useState("");
  const [pk, setPk] = useState<string[]>([]);
  const [bio, setBio] = useState<Biography | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [revealed, setRevealed] = useState<Record<string, string | null>>({});
  const [tab, setTab] = useState<StoryTab>("overview");
  const [trail, setTrail] = useState<Visit[]>([]);
  const [mode, setMode] = useState<"key" | "value">("key");
  const [value, setValue] = useState("");
  const [found, setFound] = useState<FindResult | null>(null);
  const [finding, setFinding] = useState(false);
  const [check, setCheck] = useState<{ for: string; result: CheckUp | null; error?: string } | null>(null);
  const [copied, setCopied] = useState(false);

  const current = tables.data?.find((t) => t.table === tableQuery) ?? null;
  const known = (t: string) => tables.data?.some((x) => x.table === t) ?? false;

  const open = useCallback(
    async (v: Visit, how: "new" | "back" | "refresh") => {
      setTableQuery(v.table);
      setPk(v.pk);
      setBusy(true);
      setError(null);
      setRevealed({});
      if (how !== "refresh") setTab("health");
      const key = `${v.table}:${v.pk.join()}`;
      if (how !== "refresh") setCheck(null);
      try {
        const b = await seanceApi.summon(sessionId, v.table, v.pk);
        setBio(b);
        if (!b.found) setTab("logs");
        if (b.found) {
          seanceApi
            .checkup(sessionId, v.table, v.pk)
            .then((result) => setCheck({ for: key, result }))
            .catch((e) => setCheck({ for: key, result: null, error: errorMessage(e) }));
        }
        if (how === "new") setTrail((t) => [...t.filter((x) => !(x.table === v.table && x.pk.join() === v.pk.join())), v].slice(-8));
      } catch (err) {
        setError(errorMessage(err));
      } finally {
        setBusy(false);
      }
    },
    [sessionId],
  );

  async function reveal(column: string) {
    if (!bio) return;
    if (column in revealed) {
      setRevealed(({ [column]: _drop, ...rest }) => rest);
      return;
    }
    try {
      const v = await seanceApi.reveal(sessionId, bio.table, bio.pk.map((p) => p[1]), column);
      setRevealed((r) => ({ ...r, [column]: v }));
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function findValue() {
    setFinding(true);
    setError(null);
    setFound(null);
    try {
      setFound(await seanceApi.find(sessionId, value));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setFinding(false);
    }
  }

  const back = trail.length >= 2 ? trail[trail.length - 2] : null;
  const story = bio ? buildStory(bio, CHILD_CAP) : [];
  const mentions = bio?.mentions ?? [];
  const singleKey = bio && bio.pk.length === 1 ? (bio.pk[0]?.[1] ?? null) : null;
  const parents = bio?.links.filter((l) => l.relation.endsWith("parent")) ?? [];
  const children = bio?.links.filter((l) => l.relation.endsWith("child")) ?? [];
  const bioKey = bio ? `${bio.table}:${bio.pk.map((p) => p[1]).join()}` : "";
  const checkup = check && check.for === bioKey ? check : null;
  const findings = bio ? rowFindings(bio, checkup?.result ?? null) : [];
  const headline = healthHeadline(findings);

  const linkRow = (l: Linked) => (
    <tr key={`${l.relation}-${l.table}-${l.key}-${l.via}`} className="border-t border-border/60">
      <td className="py-1.5 pr-3 text-muted-foreground">{RELATION_WORDS[l.relation]}</td>
      <td className="py-1.5 pr-3 font-mono">{l.table}</td>
      <td className="py-1.5 pr-3 font-mono">{l.key}</td>
      <td className="py-1.5 pr-3">
        {l.exists ? <span className="text-ok">exists</span> : <span className="text-bad">missing</span>}
        {l.same_xmin && (
          <span className="ml-2 text-accent" title="Same transaction id as this row">
            · same transaction
          </span>
        )}
      </td>
      <td className="py-1.5 text-right">
        {l.exists && known(l.table) && !l.key.includes(",") ? (
          <button
            className="inline-flex items-center gap-1 rounded border border-border px-2 py-0.5 hover:bg-muted"
            onClick={() => void open({ table: l.table, pk: [l.key] }, "new")}
          >
            Open <ArrowRight className="size-3" />
          </button>
        ) : null}
      </td>
    </tr>
  );

  return (
    <div className="h-full overflow-auto">
      <div className="mx-auto max-w-5xl space-y-4 p-5">
        {/* 1. Which row? */}
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (mode === "value") {
              if (value.trim()) void findValue();
            } else if (current) void open({ table: current.table, pk: pk.slice(0, current.pk.length) }, "new");
          }}
          className="rounded-lg border border-border bg-card p-4"
        >
          <div className="mb-3 flex flex-wrap items-center gap-2">
            <Ghost className="size-5 text-accent" />
            <div className="min-w-0 flex-1">
              <div className="font-semibold">Look up one row</div>
              <div className="text-xs text-muted-foreground">
                See where it came from, what it is connected to, whether anything about it looks wrong, and which logs mention it. Read-only;
                values stay masked unless you reveal them.
              </div>
            </div>
            <Segmented<"key" | "value">
              value={mode}
              onChange={setMode}
              options={[
                { value: "key", label: "By table and key", title: "You know the table and the row's key" },
                { value: "value", label: <><ScanSearch className="size-3.5" /> By any value</>, title: "Paste an email, order number or id; Strata finds the rows" },
              ]}
            />
          </div>
          {mode === "value" && (
            <>
              <div className="flex flex-wrap items-end gap-3">
                <div className="min-w-0 flex-1 space-y-1.5">
                  <Label htmlFor="seance-value">Value</Label>
                  <Input
                    id="seance-value"
                    className="font-mono"
                    placeholder="an email, an order number, a UUID…"
                    value={value}
                    onChange={(e) => setValue(e.target.value)}
                    spellCheck={false}
                    autoFocus
                  />
                </div>
                <Button type="submit" disabled={finding || !value.trim()}>
                  {finding ? <Loader2 className="animate-spin" /> : <Search />} Find rows
                </Button>
              </div>
              <p className="mt-1.5 text-[11px] text-muted-foreground">
                Searches every table, but only columns with an index, so it stays fast and light on the database. Exact matches only.
              </p>
              {found && <FindResults r={found} onOpen={(t, k) => { setMode("key"); void open({ table: t, pk: k }, "new"); }} />}
            </>
          )}
          <div className={cn("flex flex-wrap items-end gap-3", mode === "value" && "hidden")}>
            <div className="space-y-1.5">
              <Label htmlFor="seance-table">Table</Label>
              <Input
                id="seance-table"
                list="seance-tables"
                className="w-64 font-mono"
                placeholder={tables.loading ? "loading…" : "type to search tables"}
                value={tableQuery}
                onChange={(e) => {
                  setTableQuery(e.target.value);
                  setPk([]);
                }}
                spellCheck={false}
              />
              <datalist id="seance-tables">
                {tables.data?.map((t) => (
                  <option key={t.table} value={t.table}>
                    {`~${Math.max(0, Math.round(t.row_estimate)).toLocaleString("en")} rows`}
                  </option>
                ))}
              </datalist>
            </div>
            {current?.pk.map((k, i) => (
              <div key={k} className="space-y-1.5">
                <Label htmlFor={`pk-${k}`}>
                  {k} <span className="font-normal normal-case text-muted-foreground">({current.pk_types[i]})</span>
                </Label>
                <Input
                  id={`pk-${k}`}
                  className="w-56 font-mono"
                  value={pk[i] ?? ""}
                  autoFocus={i === 0}
                  onChange={(e) => {
                    const next = [...pk];
                    next[i] = e.target.value;
                    setPk(next);
                  }}
                />
              </div>
            ))}
            <Button type="submit" disabled={!current || busy || current.pk.some((_, i) => !pk[i]?.trim())}>
              {busy ? <Loader2 className="animate-spin" /> : <Search />} Summon
            </Button>
            {tableQuery && !current && !tables.loading && <span className="pb-2 text-xs text-warn">Pick a table from the list (only tables with a primary key).</span>}
          </div>
          {trail.length > 0 && (
            <div className="mt-3 flex flex-wrap items-center gap-1 border-t border-border pt-2 text-xs">
              {back && (
                <button type="button" className="mr-1 inline-flex items-center gap-1 rounded px-1.5 py-0.5 hover:bg-muted" onClick={() => {
                  setTrail((t) => t.slice(0, -1));
                  void open(back, "back");
                }}>
                  <ArrowLeft className="size-3" /> Back
                </button>
              )}
              <span className="text-muted-foreground">Path:</span>
              {trail.map((v, i) => (
                <span key={`${v.table}:${v.pk.join()}`} className="inline-flex items-center gap-1">
                  {i > 0 && <ChevronRight className="size-3 text-muted-foreground" />}
                  <button
                    type="button"
                    className={cn("rounded px-1.5 py-0.5 font-mono hover:bg-muted", i === trail.length - 1 && "bg-accent/12")}
                    onClick={() => {
                      setTrail((t) => t.slice(0, i + 1));
                      void open(v, "back");
                    }}
                  >
                    {v.table.split(".").pop()} {v.pk.join(", ")}
                  </button>
                </span>
              ))}
            </div>
          )}
        </form>

        {(error ?? tables.error) && <div className="rounded-md border border-bad/40 bg-bad/5 px-3 py-2 text-xs text-bad">{error ?? tables.error}</div>}

        {!bio && !busy && (
          <EmptyState icon={Ghost} title="Pick a table and a key">
            For example <span className="font-mono">orders</span> and <span className="font-mono">1042</span>. You get a short summary first,
            then the row's connections, its log lines, its (masked) data and the technical details behind each statement. Click any linked row
            to follow the trail.
          </EmptyState>
        )}

        {/* 2. The story */}
        {bio && (
          <section className={cn("rounded-lg border bg-card p-4", bio.found ? "border-border" : "border-bad/40")}>
            <div className="mb-3 flex flex-wrap items-center gap-2">
              <h2 className="font-mono text-lg font-semibold">{rowTitle(bio)}</h2>
              {bio.found ? <Badge tone="ok">exists</Badge> : <Badge tone="bad">not found</Badge>}
              {bio.reliability && (
                <Badge tone={RELIABILITY_TEXT[bio.reliability.class].tone === "ok" ? "ok" : "warn"} title={RELIABILITY_TEXT[bio.reliability.class].explain}>
                  {RELIABILITY_TEXT[bio.reliability.class].label}
                </Badge>
              )}
              {busy && <Loader2 className="size-4 animate-spin text-muted-foreground" />}
              <span className="ml-auto text-[11px] text-muted-foreground">
                {bio.stats.queries} read-only queries · {bio.stats.millis} ms
              </span>
              <Button
                size="sm"
                variant="outline"
                className="h-7"
                title="Copy this row's story, health check, links and timeline as Markdown (values stay masked)"
                onClick={() => {
                  void navigator.clipboard.writeText(bioMarkdown(bio, findings, story)).then(() => {
                    setCopied(true);
                    window.setTimeout(() => setCopied(false), 1500);
                  });
                }}
              >
                <Copy /> {copied ? "Copied" : "Copy report"}
              </Button>
            </div>
            {bio.found && (
              <button
                className={cn(
                  "mb-3 flex w-full items-center gap-2 rounded-md border px-3 py-2 text-left text-sm",
                  !checkup ? "border-border" : headline.tone === "ok" ? "border-ok/30 bg-ok/5" : headline.tone === "bad" ? "border-bad/30 bg-bad/5" : "border-warn/30 bg-warn/5",
                )}
                onClick={() => setTab("health")}
              >
                {!checkup ? <Loader2 className="size-4 animate-spin text-muted-foreground" /> : <HeartPulse className={cn("size-4", TONE_CLASS[headline.tone])} />}
                <span className="font-medium">Health check:</span>
                <span>{!checkup ? "comparing this row with the rest of its table…" : headline.text}</span>
                <span className="ml-auto text-[11px] text-accent">details</span>
              </button>
            )}
            <ul className="space-y-1.5">
              {story.map((l, i) => {
                const Icon = TONE_ICON[l.tone];
                return (
                  <li key={i} className="flex items-start gap-2 text-sm">
                    <Icon className={cn("mt-0.5 size-4 shrink-0", TONE_CLASS[l.tone])} aria-hidden />
                    <span className="flex-1">{l.text}</span>
                    {l.tab && l.tab !== tab && bio.found && (
                      <button className="shrink-0 text-[11px] text-accent hover:underline" onClick={() => setTab(l.tab as StoryTab)}>
                        why?
                      </button>
                    )}
                  </li>
                );
              })}
            </ul>
            <p className="mt-3 text-[11px] text-muted-foreground">
              Statements about links and time come straight from the database (observed); “guessed” links and era placement are inferred.
              Details has the evidence for each.
            </p>
          </section>
        )}

        {/* 3. Evidence, by topic */}
        {bio && (bio.found || mentions.length > 0 || singleKey) && (
          <Tabs value={tab} onValueChange={(v) => setTab(v as StoryTab)} className="flex flex-col">
            <TabsList className="border-b border-border">
              {bio.found && (
                <TabsTrigger value="health">
                  Health check{checkup && findings.length > 0 ? ` (${findings.filter((f) => f.level !== "info").length})` : ""}
                </TabsTrigger>
              )}
              {bio.found && <TabsTrigger value="overview">Timeline</TabsTrigger>}
              {bio.found && <TabsTrigger value="connections">Connections ({bio.links.length})</TabsTrigger>}
              <TabsTrigger value="logs">Logs ({mentions.length})</TabsTrigger>
              {bio.found && <TabsTrigger value="data">Data</TabsTrigger>}
              <TabsTrigger value="details">Details</TabsTrigger>
            </TabsList>

            <TabsContent value="health" className="space-y-4 pt-4">
              <Card
                title="Health check"
                hint="Each field is compared with the rest of the table, using the statistics PostgreSQL keeps about every column, plus checks for broken links, impossible dates and duplicates."
              >
                {!checkup ? (
                  <p className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
                    <Loader2 className="size-3.5 animate-spin" /> Checking…
                  </p>
                ) : (
                  <>
                    {checkup.error && <p className="mb-2 text-xs text-bad">The value checks could not run: {checkup.error}</p>}
                    <div className={cn("mb-3 flex items-center gap-2 text-sm font-medium", TONE_CLASS[headline.tone])}>
                      <Stethoscope className="size-4" /> {headline.text}
                    </div>
                    {findings.length > 0 && (
                      <ul className="space-y-1.5">
                        {findings.map((f, i) => (
                          <FindingRow key={i} f={f} onWhy={setTab} />
                        ))}
                      </ul>
                    )}
                    {checkup.result && (
                      <p className="mt-3 text-[11px] text-muted-foreground">
                        {checkup.result.columns_checked} fields checked; {checkup.result.columns_with_stats} compared with the rest of the table.{" "}
                        {checkup.result.notes.join(" ")}
                      </p>
                    )}
                  </>
                )}
              </Card>
            </TabsContent>

            <TabsContent value="overview" className="pt-4">
              <Card title="What happened, in order" hint="Times from the row's own columns, its linked rows, commit timestamps (if enabled) and log lines.">
                {bio.timeline.length === 0 ? (
                  <p className="text-xs text-muted-foreground">No timed events: the table has no creation-time column and commit timestamps are off.</p>
                ) : (
                  <ol className="relative space-y-2.5 border-l border-border pl-4">
                    {bio.timeline.map((e, i) => (
                      <li key={i} className="text-xs">
                        <span className={cn("absolute -left-[4.5px] mt-1 size-2 rounded-full", e.status === "OBSERVED" ? "bg-observed" : "bg-inferred")} />
                        <div className="font-mono text-[11px] text-muted-foreground">{e.at?.replace("T", " ") ?? "(no time)"}</div>
                        <div className="text-sm">{e.label}</div>
                        <div className="text-[10px] text-muted-foreground">
                          {e.status === "OBSERVED" ? "seen in the data" : "inferred"} · {e.source}
                        </div>
                      </li>
                    ))}
                  </ol>
                )}
              </Card>
            </TabsContent>

            <TabsContent value="connections" className="space-y-4 pt-4">
              {bio.links.length === 0 ? (
                <Card>
                  <p className="text-xs text-muted-foreground">No connected rows were found. Tables that could not be checked are listed under Details.</p>
                </Card>
              ) : (
                <>
                  <Card title="Map" hint="Rows it belongs to on the left, rows that belong to it on the right. Red: missing. Dashed: guessed from a column name, no constraint.">
                    <RowGraph bio={bio} />
                  </Card>
                  <Card title="List" hint="Open a row to look it up the same way; Back returns here.">
                    <table className="w-full text-xs">
                      <tbody>
                        {parents.map(linkRow)}
                        {children.map(linkRow)}
                      </tbody>
                    </table>
                  </Card>
                </>
              )}
            </TabsContent>

            <TabsContent value="logs" className="space-y-4 pt-4">
              <Card
                title={mentions.length ? `${mentions.length} log line(s) mention this row` : "No log lines mention this row yet"}
                hint={
                  <>
                    Matched by ids that point at this table (<span className="font-mono">order_id</span>, <span className="font-mono">orderId</span>,
                    foreign-key names like <span className="font-mono">buyer_id</span>), or for UUIDs and other long keys, anywhere in the text. Only
                    log results that are open in this window are searched.
                  </>
                }
              >
                {mentions.length > 0 && (
                  <ol className="mb-3 max-h-80 space-y-1 overflow-auto text-xs">
                    {mentions.map((m) => (
                      <li key={`${m.source_id}-${m.event_id}`} className="flex items-start gap-2 border-b border-border/50 pb-1 last:border-0">
                        <FileText className="mt-0.5 size-3 shrink-0 text-observed" />
                        <span className="w-36 shrink-0 font-mono text-[11px] text-muted-foreground">{new Date(m.ts_ms).toISOString().replace("T", " ").slice(0, 19)}</span>
                        {m.level && (
                          <Badge tone={/^(error|fatal)$/i.test(m.level) ? "bad" : /^warn/i.test(m.level) ? "warn" : "neutral"}>{m.level.toLowerCase()}</Badge>
                        )}
                        <span className="min-w-0 flex-1 truncate font-mono" title={m.preview}>
                          {m.preview}
                        </span>
                        <span className="shrink-0 text-[10px] text-muted-foreground">
                          {m.source_id} · {m.via}
                          {m.weak_id && <span className="text-warn"> · short id, could be a coincidence</span>}
                        </span>
                      </li>
                    ))}
                  </ol>
                )}
                {singleKey && (
                  <LogSearch key={`${bio.table}:${singleKey}`} rowKey={singleKey} onDone={() => void open({ table: bio.table, pk: [singleKey] }, "refresh")} />
                )}
              </Card>
            </TabsContent>

            <TabsContent value="data" className="pt-4">
              <Card title="Row values (masked)" hint="Reveal one field at a time; it is fetched live and never saved.">
                <table className="w-full text-xs">
                  <tbody>
                    {bio.fields.map((f) => (
                      <tr key={f.name} className="border-b border-border/60 last:border-0">
                        <td className="w-48 py-1.5 pr-2 align-top font-mono text-muted-foreground">
                          {f.name}
                          <div className="text-[10px] opacity-70">{f.data_type}</div>
                        </td>
                        <td className="break-all py-1.5 font-mono">{f.name in revealed ? (revealed[f.name] ?? "NULL") : f.masked}</td>
                        <td className="w-20 py-1.5 text-right align-top">
                          {!f.is_null && (
                            <button
                              className="inline-flex items-center gap-1 text-muted-foreground hover:text-foreground"
                              onClick={() => void reveal(f.name)}
                            >
                              {f.name in revealed ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
                              {f.name in revealed ? "hide" : "reveal"}
                            </button>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </Card>
            </TabsContent>

            <TabsContent value="details" className="space-y-4 pt-4">
              {bio.reliability && (
                <Card title={`Transaction id (xmin): ${RELIABILITY_TEXT[bio.reliability.class].label.toLowerCase()}`} hint={RELIABILITY_TEXT[bio.reliability.class].explain}>
                  <p className="text-xs text-muted-foreground">
                    {bio.reliability.reason} Neighbours checked: {bio.reliability.neighbours} ({bio.reliability.neighbours_same_xmin} with the same
                    transaction id). Commit time: {bio.commit_ts ?? "unknown"}. {bio.commit_ts_note}
                  </p>
                </Card>
              )}
              {bio.siblings.length > 0 && (
                <Card title="Compared with similar rows" hint="Do rows like this one usually have related rows that this one lacks?">
                  <ul className="space-y-1 text-xs">
                    {bio.siblings.map((s) => (
                      <li key={s.child_table} className={s.suspicious ? "text-warn" : ""}>
                        <span className="font-mono">{s.child_table}</span>: {s.reason}
                      </li>
                    ))}
                  </ul>
                </Card>
              )}
              {bio.eras.length > 0 && (
                <Card title="Where it sits among the data's eras" hint="From the latest Dig Site scan of this database.">
                  <ul className="space-y-1 text-xs">
                    {bio.eras.map((e) => (
                      <li key={`${e.table}-${e.boundary}`} className={e.convention.startsWith("violates") ? "text-warn" : ""}>
                        {e.boundary}: {e.side === "inside" ? "during" : e.side} the change ({e.lo_label.slice(0, 10)} – {e.hi_label.slice(0, 10)}),{" "}
                        {e.convention.replace("_", " ")}
                        {e.note ? ` · ${e.note}` : ""}
                      </li>
                    ))}
                  </ul>
                </Card>
              )}
              {bio.not_checked.length > 0 && (
                <Card title="Not checked" hint="These relations would need a full table scan, so Séance skipped them to stay light on the database.">
                  <ul className="space-y-1 text-xs">
                    {bio.not_checked.map((n) => (
                      <li key={`${n.table}-${n.via}`}>
                        <span className="font-mono">{n.table}</span> <span className="text-muted-foreground">({n.relation.replace("_", " ")})</span>: {n.reason}
                      </li>
                    ))}
                  </ul>
                </Card>
              )}
              <Card title="Evidence" hint="Each statement with its source and whether it was observed or inferred.">
                <ClaimList claims={bio.claims} />
              </Card>
              {(bio.limits.length > 0 || bio.stats.truncated.length > 0) && (
                <Card title="Limits of this lookup">
                  <ul className="space-y-0.5 text-xs text-muted-foreground">
                    {[...bio.limits, ...bio.stats.truncated].map((l) => (
                      <li key={l}>· {l}</li>
                    ))}
                  </ul>
                </Card>
              )}
            </TabsContent>
          </Tabs>
        )}
      </div>
    </div>
  );
}
