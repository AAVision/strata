import { useCallback, useEffect, useRef, useState } from "react";
import { Eye, EyeOff, Layers, Loader2, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { errorMessage } from "@/lib/api";
import { logsApi, type EventDetail, type EventView, type Page, type PageFilter } from "@/lib/logsApi";
import { formatTs } from "@/lib/time";
import { cn } from "@/lib/utils";
import { useVirtualRows } from "@/lib/virtual";
import { LevelBadge } from "./bits";

const ROW_H = 26;
const PAGE = 300;

interface Props {
  resultId: string;
  filter: PageFilter;
  initial: Page | null;
  version: number;
  onFilter: (f: PageFilter) => void;
}

function idLabel(k: EventView["ids"][number]["kind"]): string {
  return k.type === "entity" ? `${k.name}_id` : `${k.type}_id`;
}

/** Virtualized, paged list of redacted events, with a detail drawer. */
export function EventsPanel({ resultId, filter, initial, version, onFilter }: Props) {
  const [rows, setRows] = useState<EventView[]>(initial?.rows ?? []);
  const [total, setTotal] = useState(initial?.total_matching ?? 0);
  const [loadingMore, setLoadingMore] = useState(false);
  const [selected, setSelected] = useState<number | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const range = useVirtualRows(listRef, rows.length, ROW_H);
  const filterKey = JSON.stringify(filter);

  // Reload when the filter, result or version (follow updates) changes.
  useEffect(() => {
    let alive = true;
    logsApi
      .page(resultId, filter, 0, PAGE)
      .then((p) => {
        if (!alive) return;
        setRows(p.rows);
        setTotal(p.total_matching);
        listRef.current?.scrollTo({ top: 0 });
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [resultId, filterKey, version]);

  const loadMore = useCallback(() => {
    if (loadingMore || rows.length >= total) return;
    setLoadingMore(true);
    logsApi
      .page(resultId, filter, rows.length, PAGE)
      .then((p) => setRows((r) => [...r, ...p.rows]))
      .finally(() => setLoadingMore(false));
  }, [loadingMore, rows.length, total, resultId, filter]);

  // Infinite scroll: fetch the next page when the viewport nears the end of what is loaded.
  const onScroll = () => {
    if (range.end >= rows.length - 40 && rows.length < total) loadMore();
  };

  const chips: Array<[keyof PageFilter, string]> = [];
  if (filter.incident) chips.push(["incident", `incident ${filter.incident.slice(0, 8)}`]);
  if (filter.pattern) chips.push(["pattern", `pattern ${filter.pattern.slice(0, 8)}`]);
  if (filter.id_value) chips.push(["id_value", `id = ${filter.id_value}`]);
  if (filter.stream) chips.push(["stream", `stream ${filter.stream}`]);
  if (filter.min_level) chips.push(["min_level", `level ≥ ${filter.min_level}`]);
  if (filter.text) chips.push(["text", `contains “${filter.text}”`]);

  return (
    <div className="flex h-full min-h-0">
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="flex flex-wrap items-center gap-1.5 border-b border-border px-3 py-1.5 text-xs">
          <span className="text-muted-foreground">{total.toLocaleString("en")} events</span>
          {chips.map(([k, label]) => (
            <button
              key={k}
              onClick={() => onFilter({ ...filter, [k]: null })}
              className="inline-flex items-center gap-1 rounded-full border border-accent/50 bg-accent/10 px-2 py-px text-[11px]"
            >
              {label} <X className="size-3" />
            </button>
          ))}
          <div className="flex-1" />
          <button
            className="text-[11px] text-muted-foreground hover:text-foreground"
            onClick={() => onFilter({ ...filter, oldest_first: !filter.oldest_first })}
          >
            {filter.oldest_first ? "oldest first" : "newest first"}
          </button>
        </div>
        <div ref={listRef} onScroll={onScroll} className="min-h-0 flex-1 overflow-auto font-mono text-xs">
          {rows.length === 0 ? (
            <p className="p-6 text-center font-sans text-muted-foreground">No events match.</p>
          ) : (
            <div style={{ height: range.totalHeight, position: "relative" }}>
              <div style={{ transform: `translateY(${range.offsetTop}px)` }}>
                {rows.slice(range.start, range.end).map((r) => (
                  <button
                    key={r.idx}
                    onClick={() => setSelected(r.idx)}
                    style={{ height: ROW_H }}
                    className={cn(
                      "flex w-full items-center gap-2 border-b border-border/50 px-3 text-left",
                      selected === r.idx ? "bg-accent/12" : "hover:bg-muted/60",
                    )}
                  >
                    <span className={cn("shrink-0 text-muted-foreground", selected === null ? "w-36" : "w-24")}>{selected === null ? formatTs(r.timestamp_ms) : formatTs(r.timestamp_ms).slice(-12)}</span>
                    <LevelBadge level={r.level} />
                    {selected === null && (
                      <span className="w-28 shrink-0 truncate text-muted-foreground" title={r.stream}>
                        {r.stream}
                      </span>
                    )}
                    <span className="min-w-0 flex-1 truncate">{r.preview.split("\n")[0]}</span>
                    {r.multiline && (
                      <span className="inline-flex shrink-0 items-center gap-0.5 text-[10px] text-muted-foreground" title="multi-line record">
                        <Layers className="size-3" />
                        {r.joined > 1 ? r.joined : ""}
                      </span>
                    )}
                  </button>
                ))}
              </div>
            </div>
          )}
          {loadingMore && (
            <div className="flex items-center gap-2 p-2 font-sans text-muted-foreground">
              <Loader2 className="size-3.5 animate-spin" /> loading…
            </div>
          )}
        </div>
      </div>
      {selected !== null && (
        <EventDrawer
          key={`${resultId}:${selected}`}
          resultId={resultId}
          idx={selected}
          onClose={() => setSelected(null)}
          onPivot={(v) => onFilter({ ...filter, id_value: v, incident: null, pattern: null })}
          onStream={(s) => onFilter({ ...filter, stream: s })}
        />
      )}
    </div>
  );
}

function EventDrawer({
  resultId,
  idx,
  onClose,
  onPivot,
  onStream,
}: {
  resultId: string;
  idx: number;
  onClose: () => void;
  onPivot: (v: string) => void;
  onStream: (s: string) => void;
}) {
  const [detail, setDetail] = useState<EventDetail | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    logsApi
      .event(resultId, idx, false)
      .then((d) => alive && setDetail(d))
      .catch((e) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [resultId, idx]);

  const toggleReveal = () => {
    if (!detail) return;
    logsApi.event(resultId, idx, !detail.revealed).then(setDetail).catch((e) => setError(errorMessage(e)));
  };

  return (
    <aside className="flex w-[42%] min-w-80 shrink-0 flex-col border-l border-border bg-card">
      <div className="flex items-center gap-2 border-b border-border px-3 py-2">
        {detail && <LevelBadge level={detail.view.level} />}
        <span className="font-mono text-xs">{detail ? formatTs(detail.view.timestamp_ms) : "…"}</span>
        <div className="flex-1" />
        {detail && (
          <Button variant="ghost" size="sm" onClick={toggleReveal} title="Redaction is best-effort; reveal shows this one event unredacted">
            {detail.revealed ? <EyeOff /> : <Eye />} {detail.revealed ? "Redact" : "Reveal"}
          </Button>
        )}
        <button onClick={onClose} className="rounded p-1 text-muted-foreground hover:bg-muted" aria-label="Close">
          <X className="size-4" />
        </button>
      </div>
      {error && <p className="p-3 text-xs text-bad">{error}</p>}
      {detail && (
        <div className="min-h-0 flex-1 space-y-3 overflow-auto p-3 text-xs">
          {detail.revealed && <p className="rounded bg-warn/10 px-2 py-1 text-warn">Showing unredacted text for this event only.</p>}
          <pre className="whitespace-pre-wrap break-words rounded-md border border-border bg-background p-2 font-mono text-[11px] leading-relaxed">
            {detail.message}
          </pre>
          {detail.truncated && <p className="text-warn">Message was longer than 256 KB and was truncated.</p>}
          {detail.view.ids.length > 0 && (
            <div>
              <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">Extracted ids (click to pivot)</div>
              <div className="flex flex-wrap gap-1.5">
                {detail.view.ids.map((i) => (
                  <button
                    key={`${idLabel(i.kind)}:${i.value}`}
                    onClick={() => onPivot(i.value)}
                    className="rounded border border-observed/40 px-1.5 py-px font-mono text-[11px] text-observed hover:bg-observed/10"
                    title={`from ${i.source} (${i.provenance})`}
                  >
                    {idLabel(i.kind)}={i.value}
                  </button>
                ))}
              </div>
            </div>
          )}
          {detail.fields !== null && detail.fields !== undefined && (
            <div>
              <div className="mb-1 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">Fields</div>
              <pre className="overflow-auto rounded-md border border-border bg-background p-2 font-mono text-[11px]">
                {JSON.stringify(detail.fields, null, 2)}
              </pre>
            </div>
          )}
          <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 font-mono text-[11px] text-muted-foreground">
            <dt>group</dt>
            <dd className="break-all">{detail.view.group}</dd>
            <dt>stream</dt>
            <dd className="break-all">
              <button className="hover:text-foreground hover:underline" onClick={() => onStream(detail.view.stream)}>
                {detail.view.stream}
              </button>
            </dd>
            {detail.ingestion_ms !== null && (
              <>
                <dt>ingested</dt>
                <dd>
                  {formatTs(detail.ingestion_ms)} ({Math.round((detail.ingestion_ms - detail.view.timestamp_ms) / 1000)}s after)
                </dd>
              </>
            )}
            {detail.view.joined > 1 && (
              <>
                <dt>joined</dt>
                <dd>{detail.view.joined} log events merged into one record</dd>
              </>
            )}
            <dt>event id</dt>
            <dd className="break-all">{String(detail.raw_ref.event_id ?? "")}</dd>
          </dl>
        </div>
      )}
    </aside>
  );
}
