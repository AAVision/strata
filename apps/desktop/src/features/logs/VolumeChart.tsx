import { useEffect, useMemo, useRef, useState } from "react";
import { axisBottom } from "d3-axis";
import { brushX, type D3BrushEvent } from "d3-brush";
import { scaleLinear, scaleTime } from "d3-scale";
import { select } from "d3-selection";
import type { Bucket } from "@/lib/logsApi";
import { formatTs } from "@/lib/time";

const H = 92;
const M = { top: 6, right: 8, bottom: 18, left: 34 };
const SERIES: { key: keyof Omit<Bucket, "start_ms">; cls: string; label: string }[] = [
  { key: "error", cls: "fill-bad", label: "error" },
  { key: "warn", cls: "fill-warn/80", label: "warn" },
  { key: "info", cls: "fill-observed/50", label: "info" },
  { key: "other", cls: "fill-muted-foreground/30", label: "other" },
];

/** Stacked bars on a d3 time scale, an axis, hover readout and a brush that zooms. */
export function VolumeChart({ buckets, bucketMs, onZoom }: { buckets: Bucket[]; bucketMs: number; onZoom?: (s: number, e: number) => void }) {
  const wrap = useRef<HTMLDivElement>(null);
  const axisRef = useRef<SVGGElement>(null);
  const brushRef = useRef<SVGGElement>(null);
  const [width, setWidth] = useState(600);
  const [hover, setHover] = useState<number | null>(null);

  useEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const ro = new ResizeObserver((e) => {
      const w = e[0]?.contentRect.width;
      if (w) setWidth(Math.max(240, Math.floor(w)));
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const { x, y, bars } = useMemo(() => {
    const t0 = buckets[0]?.start_ms ?? 0;
    const t1 = (buckets[buckets.length - 1]?.start_ms ?? 0) + bucketMs;
    const x = scaleTime().domain([new Date(t0), new Date(t1)]).range([M.left, width - M.right]);
    const max = Math.max(1, ...buckets.map((b) => b.error + b.warn + b.info + b.other));
    const y = scaleLinear().domain([0, max]).nice().range([H - M.bottom, M.top]);
    const bars = buckets.map((b) => {
      let acc = 0;
      const segs = SERIES.map((s) => {
        const v = b[s.key];
        const y0 = y(acc);
        acc += v;
        return { cls: s.cls, v, y: y(acc), h: y0 - y(acc) };
      });
      const x0 = x(new Date(b.start_ms));
      const x1 = x(new Date(b.start_ms + bucketMs));
      return { x: x0, w: Math.max(1, x1 - x0 - 1), segs };
    });
    return { x, y, bars };
  }, [buckets, bucketMs, width]);

  useEffect(() => {
    if (axisRef.current) {
      select(axisRef.current)
        .call(axisBottom(x).ticks(Math.max(2, Math.floor(width / 110))).tickSizeOuter(0))
        .call((g) => g.selectAll("text").attr("class", "fill-muted-foreground").style("font-size", "10px"))
        .call((g) => g.selectAll("line,path").attr("class", "stroke-border"));
    }
  }, [x, width]);

  useEffect(() => {
    if (!brushRef.current || !onZoom) return;
    const g = select(brushRef.current);
    const b = brushX<unknown>()
      .extent([
        [M.left, M.top],
        [width - M.right, H - M.bottom],
      ])
      .on("end", (ev: D3BrushEvent<unknown>) => {
        const sel = ev.selection as [number, number] | null;
        if (!sel || !ev.sourceEvent) return;
        const [a, z] = sel.map((px) => x.invert(px).getTime());
        g.call(b.move, null);
        if (a !== undefined && z !== undefined && z - a > 1000) onZoom(Math.floor(a), Math.ceil(z));
      });
    g.call(b);
    g.selectAll(".selection").attr("class", "selection strata-brush");
    return () => {
      g.on(".brush", null);
    };
  }, [x, width, onZoom]);

  const hb = hover !== null ? buckets[hover] : undefined;
  const yMax = y.domain()[1] ?? 0;
  return (
    <div ref={wrap} className="relative">
      <svg width={width} height={H} role="img" aria-label="Event volume over time">
        <text x={M.left - 4} y={M.top + 8} textAnchor="end" className="fill-muted-foreground" fontSize={10}>
          {yMax}
        </text>
        {bars.map((b, i) => (
          <g key={i} onMouseEnter={() => setHover(i)} onMouseLeave={() => setHover(null)}>
            <rect x={b.x} y={M.top} width={b.w + 1} height={H - M.bottom - M.top} className={hover === i ? "fill-muted" : "fill-transparent"} />
            {b.segs.map((s) => (s.v > 0 ? <rect key={s.cls} x={b.x} y={s.y} width={b.w} height={Math.max(0.5, s.h)} className={s.cls} /> : null))}
          </g>
        ))}
        <g ref={axisRef} transform={`translate(0,${H - M.bottom})`} />
        {onZoom && <g ref={brushRef} />}
      </svg>
      <div className="pointer-events-none absolute right-1 top-0 rounded border border-border bg-card/95 px-2 py-0.5 font-mono text-[10px] text-muted-foreground shadow-sm">
        {hb ? (
          <>
            {formatTs(hb.start_ms)} · <span className="text-bad">{hb.error} err</span> · <span className="text-warn">{hb.warn} warn</span> · {hb.info + hb.other} other
          </>
        ) : onZoom ? (
          "drag to zoom"
        ) : (
          "volume by level"
        )}
      </div>
    </div>
  );
}
