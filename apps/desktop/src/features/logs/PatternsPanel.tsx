import type { Analysis } from "@/lib/logsApi";
import { ago } from "@/lib/time";
import { LevelBadge, Sparkline } from "./bits";

/** Non-error messages clustered by template (numbers, ids and quoted values removed). */
export function PatternsPanel({ analysis, onShowEvents }: { analysis: Analysis; onShowEvents: (patternId: string) => void }) {
  if (analysis.patterns.length === 0) return <p className="p-8 text-center text-muted-foreground">No patterns.</p>;
  return (
    <div className="h-full overflow-auto">
      <div className="sticky top-0 z-10 grid grid-cols-[1fr_80px_100px_100px] gap-3 border-b border-border bg-background px-4 py-1.5 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">
        <span>Message pattern</span>
        <span className="text-right">count</span>
        <span>last seen</span>
        <span>trend</span>
      </div>
      {analysis.patterns.map((p) => (
        <button
          key={p.id}
          onClick={() => onShowEvents(p.id)}
          className="grid w-full grid-cols-[1fr_80px_100px_100px] items-center gap-3 border-b border-border px-4 py-1.5 text-left hover:bg-muted/60"
        >
          <span className="flex min-w-0 items-center gap-2">
            <LevelBadge level={p.max_level} />
            <span className="truncate font-mono text-xs" title={p.template}>
              {p.template || "(empty)"}
            </span>
          </span>
          <span className="text-right tabular-nums">{p.count.toLocaleString("en")}</span>
          <span className="text-xs text-muted-foreground">{ago(p.last_seen_ms)}</span>
          <Sparkline values={p.spark} className="[&_rect]:fill-observed/60" />
        </button>
      ))}
      {analysis.patterns_overflow > 0 && (
        <p className="p-3 text-[11px] text-warn">{analysis.patterns_overflow} events had patterns beyond the 5,000-pattern cap.</p>
      )}
    </div>
  );
}
