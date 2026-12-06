import { useState } from "react";
import { ChevronDown, ChevronRight, ListFilter } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import type { Analysis, Incident } from "@/lib/logsApi";
import { ago, formatTs } from "@/lib/time";
import { cn } from "@/lib/utils";
import { CATEGORY_LABEL, LevelBadge, Sparkline } from "./bits";

interface Props {
  analysis: Analysis;
  onShowEvents: (incidentId: string) => void;
  onPivotId: (value: string) => void;
}

/** Duplicates grouped by fingerprint: thousands of identical traces become one row. */
export function IncidentsPanel({ analysis, onShowEvents, onPivotId }: Props) {
  const [open, setOpen] = useState<string | null>(null);
  if (analysis.incidents.length === 0) {
    return (
      <div className="p-8 text-center text-muted-foreground">
        No errors in this result. (That only covers what was fetched and logged: absence of evidence is not evidence of
        absence.)
      </div>
    );
  }
  return (
    <div className="h-full overflow-auto">
      <div className="sticky top-0 z-10 grid grid-cols-[1fr_80px_110px_100px] gap-3 border-b border-border bg-background px-4 py-1.5 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">
        <span>Incident (grouped by identical signature)</span>
        <span className="text-right">count</span>
        <span>last seen</span>
        <span>trend</span>
      </div>
      {analysis.incidents.map((inc) => (
        <IncidentRow
          key={inc.id}
          inc={inc}
          open={open === inc.id}
          onToggle={() => setOpen(open === inc.id ? null : inc.id)}
          onShowEvents={onShowEvents}
          onPivotId={onPivotId}
        />
      ))}
      {analysis.incidents_overflow > 0 && (
        <p className="p-3 text-[11px] text-warn">{analysis.incidents_overflow} events belonged to incidents beyond the 10,000-incident cap.</p>
      )}
    </div>
  );
}

function IncidentRow({
  inc,
  open,
  onToggle,
  onShowEvents,
  onPivotId,
}: {
  inc: Incident;
  open: boolean;
  onToggle: () => void;
  onShowEvents: (id: string) => void;
  onPivotId: (v: string) => void;
}) {
  return (
    <div className={cn("border-b border-border", open && "bg-card")}>
      <button onClick={onToggle} className="grid w-full grid-cols-[1fr_80px_110px_100px] items-center gap-3 px-4 py-2 text-left hover:bg-muted/60">
        <span className="flex min-w-0 items-center gap-2">
          {open ? <ChevronDown className="size-3.5 shrink-0" /> : <ChevronRight className="size-3.5 shrink-0" />}
          <LevelBadge level={inc.max_level} />
          <Badge>{CATEGORY_LABEL[inc.category]}</Badge>
          <span className="truncate font-mono text-xs" title={inc.title}>
            {inc.title}
          </span>
        </span>
        <span className="text-right font-semibold tabular-nums">{inc.count.toLocaleString("en")}</span>
        <span className="text-xs text-muted-foreground" title={formatTs(inc.last_seen_ms)}>
          {ago(inc.last_seen_ms)}
        </span>
        <Sparkline values={inc.spark} />
      </button>
      {open && (
        <div className="space-y-2 px-10 pb-3 text-xs">
          <div className="flex flex-wrap gap-x-4 text-muted-foreground">
            <span>first seen {formatTs(inc.first_seen_ms)}</span>
            <span>last seen {formatTs(inc.last_seen_ms)}</span>
            <span>
              {inc.streams.length}
              {inc.streams_more ? "+" : ""} stream(s) in {inc.groups.join(", ")}
            </span>
          </div>
          {inc.frames.length > 0 && (
            <div>
              <span className="text-muted-foreground">where: </span>
              <span className="font-mono">{inc.frames.join("  →  ")}</span>
            </div>
          )}
          {inc.detail && <div className="font-mono text-muted-foreground">{inc.detail}</div>}
          {inc.request_ids.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-muted-foreground">request ids:</span>
              {inc.request_ids.map((r) => (
                <button
                  key={r}
                  onClick={() => onPivotId(r)}
                  className="rounded border border-observed/40 px-1.5 font-mono text-[11px] text-observed hover:bg-observed/10"
                  title="Show every event of this request"
                >
                  {r}
                </button>
              ))}
            </div>
          )}
          <button onClick={() => onShowEvents(inc.id)} className="inline-flex items-center gap-1 text-accent hover:underline">
            <ListFilter className="size-3.5" /> Show all {inc.count.toLocaleString("en")} events
          </button>
          <p className="text-[10px] text-muted-foreground">
            OBSERVED: these events share an identical normalized signature (exception type + in-app frames, or message template).
          </p>
        </div>
      )}
    </div>
  );
}
