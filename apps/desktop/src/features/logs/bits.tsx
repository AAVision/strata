import { VolumeChart } from "./VolumeChart";

import type { Bucket, Category, Level } from "@/lib/logsApi";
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

/** Stacked volume chart by level (d3). Drag across it to zoom the time range; click a bar for one bucket. */
export function Histogram({
  buckets,
  bucketMs,
  onZoom,
}: {
  buckets: Bucket[];
  bucketMs: number;
  onZoom?: (start: number, end: number) => void;
}) {
  return <VolumeChart buckets={buckets} bucketMs={bucketMs} onZoom={onZoom} />;
}
