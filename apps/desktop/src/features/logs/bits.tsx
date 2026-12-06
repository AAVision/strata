import { useState } from "react";
import type { Bucket, Category, Level } from "@/lib/logsApi";
import { formatTs } from "@/lib/time";
import { cn } from "@/lib/utils";

const LEVEL_STYLE: Record<Level, string> = {
  fatal: "bg-bad text-white",
  error: "bg-bad/15 text-bad",
  warn: "bg-warn/15 text-warn",
  info: "bg-observed/12 text-observed",
  debug: "bg-muted text-muted-foreground",
  trace: "bg-muted text-muted-foreground",
};

export function LevelBadge({ level }: { level: Level | null }) {
  return (
    <span
      className={cn(
        "inline-flex w-12 shrink-0 justify-center rounded px-1 py-px font-mono text-[10px] font-semibold uppercase",
        level ? LEVEL_STYLE[level] : "text-muted-foreground/60",
      )}
    >
      {level ?? "—"}
    </span>
  );
}

export const CATEGORY_LABEL: Record<Category, string> = {
  python_exception: "Python",
  database: "Database",
  celery_task: "Celery",
  timeout: "Timeout",
  error_log: "Error log",
};

export function Sparkline({ values, className }: { values: number[]; className?: string }) {
  const max = Math.max(1, ...values);
  const w = 96;
  const h = 20;
  const bw = w / Math.max(1, values.length);
  return (
    <svg viewBox={`0 0 ${w} ${h}`} className={cn("h-5 w-24", className)} aria-hidden>
      {values.map((v, i) => {
        const bh = v === 0 ? 0 : Math.max(1.5, (v / max) * h);
        return <rect key={i} x={i * bw + 0.5} y={h - bh} width={Math.max(1, bw - 1)} height={bh} className="fill-bad/70" />;
      })}
    </svg>
  );
}

/** Stacked volume histogram by level. Click a bar to zoom the time range to it. */
export function Histogram({
  buckets,
  bucketMs,
  onZoom,
}: {
  buckets: Bucket[];
  bucketMs: number;
  onZoom?: (start: number, end: number) => void;
}) {
  const [hover, setHover] = useState<number | null>(null);
  const totals = buckets.map((b) => b.error + b.warn + b.info + b.other);
  const max = Math.max(1, ...totals);
  const h = 64;
  const n = Math.max(1, buckets.length);
  const hb = hover !== null ? buckets[hover] : undefined;
  return (
    <div className="relative">
      <svg viewBox={`0 0 ${n * 10} ${h}`} preserveAspectRatio="none" className="h-16 w-full" role="img" aria-label="Event volume over time">
        {buckets.map((b, i) => {
          let y = h;
          const seg = (v: number, cls: string) => {
            if (v === 0) return null;
            const sh = (v / max) * (h - 2);
            y -= sh;
            return <rect key={cls} x={i * 10 + 1} y={y} width={8} height={sh} className={cls} />;
          };
          return (
            <g
              key={i}
              onMouseEnter={() => setHover(i)}
              onMouseLeave={() => setHover(null)}
              onClick={() => onZoom?.(b.start_ms, b.start_ms + bucketMs)}
              className={onZoom ? "cursor-zoom-in" : undefined}
            >
              <rect x={i * 10} y={0} width={10} height={h} className={hover === i ? "fill-muted" : "fill-transparent"} />
              {seg(b.other, "fill-muted-foreground/30")}
              {seg(b.info, "fill-observed/50")}
              {seg(b.warn, "fill-warn/80")}
              {seg(b.error, "fill-bad")}
            </g>
          );
        })}
      </svg>
      {hb && (
        <div className="pointer-events-none absolute -top-1 right-0 rounded border border-border bg-card px-2 py-1 font-mono text-[10px] shadow">
          {formatTs(hb.start_ms)} · <span className="text-bad">{hb.error} err</span> · <span className="text-warn">{hb.warn} warn</span> ·{" "}
          {hb.info + hb.other} other
        </div>
      )}
    </div>
  );
}
