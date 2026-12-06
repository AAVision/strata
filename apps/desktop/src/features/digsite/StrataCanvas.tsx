import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { brushX, type BrushBehavior, type D3BrushEvent } from "d3-brush";
import { scaleLinear, scaleTime } from "d3-scale";
import { select } from "d3-selection";
import { zoom as d3zoom, zoomIdentity, type D3ZoomEvent, type ZoomBehavior } from "d3-zoom";
import { RotateCcw, ZoomIn } from "lucide-react";
import type { EraReport } from "@/lib/erasApi";
import { GUTTER, PAD_RIGHT, TOP, type Hit, type Layout, axisLabel, eraAt, hitTest, layout, timeExtent } from "@/lib/strata";

function css(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || "#888";
}

function isDark(): boolean {
  return document.documentElement.classList.contains("dark");
}

/** Earthy layer colours, alternating light/dark so adjacent eras always contrast. */
function eraColor(i: number, dark: boolean): string {
  const light = ["#e2d3b4", "#c9ab7c", "#d8c19a", "#b38e5d", "#e8dcc4", "#a27c4f"];
  const night = ["#4a3f31", "#6b5940", "#55493a", "#7a6447", "#40372c", "#866f4f"];
  const p = dark ? night : light;
  return p[i % p.length] ?? "#c9ab7c";
}

function sameHit(a: Hit | null, b: Hit | null): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

function draw(ctx: CanvasRenderingContext2D, l: Layout, selected: Hit | null, hover: Hit | null, digX: number | null) {
  const dark = isDark();
  const fg = css("--foreground");
  const muted = css("--muted-foreground");
  const border = css("--border");
  const accent = css("--accent");
  const inferred = css("--inferred");
  const plotR = l.width - PAD_RIGHT;
  ctx.clearRect(0, 0, l.width, l.height);
  ctx.font = "11px ui-sans-serif, system-ui, sans-serif";
  ctx.textBaseline = "middle";

  // d3 time ticks across the plot, with faint grid lines.
  if (l.timeScale) {
    const ts = scaleTime()
      .domain([new Date(l.timeScale.lo / 1000), new Date(l.timeScale.hi / 1000)])
      .range([l.timeScale.x0, l.timeScale.x1]);
    const fmt = ts.tickFormat();
    ctx.fillStyle = muted;
    ctx.strokeStyle = border;
    ctx.lineWidth = 1;
    for (const t of ts.ticks(Math.max(3, Math.floor((plotR - GUTTER) / 110)))) {
      const px = Math.round(ts(t)) + 0.5;
      ctx.globalAlpha = 0.5;
      ctx.beginPath();
      ctx.moveTo(px, TOP - 4);
      ctx.lineTo(px, l.height - 22);
      ctx.stroke();
      ctx.globalAlpha = 1;
      ctx.fillText(fmt(t), px + 3, l.height - 12);
    }
  }

  // Labels in the gutter (unclipped).
  for (const row of l.rows) {
    const selRow = (selected?.kind === "boundary" || selected?.kind === "fossil" || selected?.kind === "table") && selected.table === row.t.table;
    ctx.fillStyle = selRow ? fg : muted;
    ctx.font = selRow ? "600 12px ui-sans-serif, system-ui, sans-serif" : "12px ui-sans-serif, system-ui, sans-serif";
    ctx.fillText(row.t.table, 12, row.y + 14, GUTTER - 24);
    ctx.font = "10px ui-monospace, monospace";
    ctx.fillStyle = muted;
    const sub = row.t.skipped
      ? "skipped"
      : row.t.axis
        ? `${row.t.axis.column}${row.t.axis.kind === "serial" ? " (positions)" : row.t.axis.kind === "uuidv7" ? " (UUIDv7)" : ""} · ${row.t.boundaries.length} b`
        : "no axis";
    ctx.fillText(sub, 12, row.y + 31, GUTTER - 24);
  }

  // Everything else is clipped to the plot area so zoomed strata never cover the labels.
  ctx.save();
  ctx.beginPath();
  ctx.rect(GUTTER, 0, plotR - GUTTER, l.height);
  ctx.clip();
  ctx.font = "11px ui-sans-serif, system-ui, sans-serif";

  for (const fg2 of l.faults) {
    const sel = selected?.kind === "fault" && selected.id === fg2.f.id;
    ctx.fillStyle = fg2.f.is_fault ? inferred : muted;
    ctx.globalAlpha = sel ? 0.35 : 0.2;
    for (const ri of fg2.rows) {
      const r = l.rows[ri];
      if (!r) continue;
      ctx.fillRect(fg2.x0 - 3, r.y - 5, fg2.x1 - fg2.x0 + 6, r.h + 10);
    }
    ctx.globalAlpha = 1;
    ctx.fillStyle = fg2.f.is_fault ? inferred : muted;
    ctx.fillRect(fg2.x0 - 3, 6, Math.max(fg2.x1 - fg2.x0 + 6, 22), 16);
    ctx.fillStyle = dark ? "#151412" : "#ffffff";
    ctx.fillText(fg2.f.id, fg2.x0, 14);
  }

  for (const row of l.rows) {
    if (!row.scale) {
      ctx.strokeStyle = border;
      ctx.setLineDash([4, 4]);
      ctx.strokeRect(GUTTER + 0.5, row.y + 0.5, plotR - GUTTER, row.h);
      ctx.setLineDash([]);
      ctx.fillStyle = muted;
      ctx.fillText(row.t.skipped ?? "not computable", GUTTER + 10, row.y + row.h / 2, plotR - GUTTER - 20);
      continue;
    }
    for (const s of row.segments) {
      ctx.fillStyle = eraColor(s.era, dark);
      ctx.fillRect(s.x0, row.y, s.x1 - s.x0, row.h);
    }
    for (const bg of row.boundaries) {
      if (!bg.b.gradual) continue;
      ctx.save();
      ctx.beginPath();
      ctx.rect(bg.x0, row.y, Math.max(2, bg.x1 - bg.x0), row.h);
      ctx.clip();
      ctx.strokeStyle = dark ? "#8f7a5c" : "#9c7f55";
      ctx.lineWidth = 1;
      // Hatch only the visible part of very wide (zoomed) ramps.
      const hx0 = Math.max(bg.x0, GUTTER) - row.h;
      const hx1 = Math.min(bg.x1, plotR) + row.h;
      for (let k = hx0; k < hx1; k += 6) {
        ctx.beginPath();
        ctx.moveTo(k, row.y + row.h);
        ctx.lineTo(k + row.h, row.y);
        ctx.stroke();
      }
      ctx.restore();
    }
    for (const bg of row.boundaries) {
      const sel = selected?.kind === "boundary" && selected.table === row.t.table && selected.id === bg.b.id;
      const hov = hover?.kind === "boundary" && hover.table === row.t.table && hover.id === bg.b.id;
      // Refined intervals wider than 6 px are shown as a band.
      if (!bg.b.gradual && bg.x1 - bg.x0 > 6) {
        ctx.fillStyle = sel ? accent : fg;
        ctx.globalAlpha = 0.15;
        ctx.fillRect(bg.x0, row.y, bg.x1 - bg.x0, row.h);
        ctx.globalAlpha = 1;
      }
      ctx.strokeStyle = sel ? accent : fg;
      ctx.lineWidth = sel ? 3 : hov ? 2.5 : 1.75;
      ctx.globalAlpha = bg.b.band === "low" ? 0.55 : 1;
      if (bg.b.gradual) ctx.setLineDash([5, 4]);
      const px = Math.round(bg.xm) + 0.5;
      ctx.beginPath();
      ctx.moveTo(px, row.y - 4);
      ctx.lineTo(px, row.y + row.h + 4);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.globalAlpha = 1;
      ctx.fillStyle = sel ? accent : fg;
      ctx.font = "600 10px ui-sans-serif, system-ui, sans-serif";
      ctx.fillText(bg.b.id, px + 4, row.y + 9);
      ctx.font = "11px ui-sans-serif, system-ui, sans-serif";
    }
    for (const fo of row.fossils) {
      const sel = selected?.kind === "fossil" && selected.table === row.t.table && selected.window === fo.f.window;
      ctx.fillStyle = sel ? accent : css("--observed");
      ctx.beginPath();
      ctx.arc(fo.x, row.y + row.h - 9, sel ? 4.5 : 3.2, 0, Math.PI * 2);
      ctx.fill();
    }
  }

  if (digX !== null && digX >= GUTTER) {
    ctx.strokeStyle = accent;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(Math.round(digX) + 0.5, TOP - 6);
    ctx.lineTo(Math.round(digX) + 0.5, l.height - 22);
    ctx.stroke();
  }
  ctx.restore();
}

/** Overview strip: every boundary across the time-axis tables, plus a brush for the visible range. */
function Overview({
  report,
  width,
  full,
  domain,
  onDomain,
}: {
  report: EraReport;
  width: number;
  full: [number, number];
  domain: [number, number];
  onDomain: (d: [number, number] | null) => void;
}) {
  const g = useRef<SVGGElement>(null);
  const brushRef = useRef<BrushBehavior<unknown> | null>(null);
  const h = 30;
  const sx = useMemo(() => scaleLinear().domain(full).range([GUTTER, width - PAD_RIGHT]), [full, width]);

  useEffect(() => {
    const el = g.current;
    if (!el) return;
    const sel = select(el);
    const b = brushX<unknown>()
      .extent([
        [GUTTER, 2],
        [width - PAD_RIGHT, h - 2],
      ])
      .on("brush end", (ev: D3BrushEvent<unknown>) => {
        if (!ev.sourceEvent) return; // programmatic move from the canvas zoom
        const s = ev.selection as [number, number] | null;
        if (!s) return onDomain(null);
        const a = sx.invert(s[0]);
        const z = sx.invert(s[1]);
        if (z - a > 0) onDomain([a, z]);
      });
    brushRef.current = b;
    sel.call(b);
    sel.selectAll(".selection").attr("class", "selection strata-brush");
    return () => {
      sel.on(".brush", null);
      sel.selectAll("*").remove();
    };
  }, [sx, width, onDomain]);

  // Keep the brush in sync with zoom/pan on the main canvas.
  useEffect(() => {
    const el = g.current;
    const b = brushRef.current;
    if (!el || !b) return;
    const isFull = domain[0] <= full[0] && domain[1] >= full[1];
    select(el).call(b.move, isFull ? null : [sx(domain[0]), sx(domain[1])]);
  }, [domain, full, sx]);

  const ticks: { x: number; gradual: boolean }[] = [];
  for (const t of report.tables) {
    if (!t.axis || t.axis.kind === "serial") continue;
    for (const b of t.boundaries) ticks.push({ x: sx((b.lo + b.hi) / 2), gradual: b.gradual });
  }
  return (
    <svg width={width} height={h} className="block" aria-label="Overview: drag to choose the visible time range">
      <rect x={GUTTER} y={2} width={Math.max(0, width - PAD_RIGHT - GUTTER)} height={h - 4} rx={3} className="fill-muted" />
      {ticks.map((t, i) => (
        <line key={i} x1={t.x} x2={t.x} y1={5} y2={h - 5} className="stroke-foreground/60" strokeDasharray={t.gradual ? "2 2" : undefined} />
      ))}
      <text x={GUTTER - 8} y={h / 2 + 3} textAnchor="end" fontSize={10} className="fill-muted-foreground">
        overview
      </text>
      <g ref={g} />
    </svg>
  );
}

export function StrataCanvas({
  report,
  selected,
  onSelect,
}: {
  report: EraReport;
  selected: Hit | null;
  onSelect: (h: Hit | null) => void;
}) {
  const wrap = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const zoomRef = useRef<ZoomBehavior<HTMLCanvasElement, unknown> | null>(null);
  const [width, setWidth] = useState(900);
  const [hover, setHover] = useState<Hit | null>(null);
  const [dig, setDig] = useState<{ x: number; y: number } | null>(null);
  const [themeTick, setThemeTick] = useState(0);
  const full = useMemo(() => timeExtent(report), [report]);
  const [domain, setDomain] = useState<[number, number] | null>(null);
  const l = useMemo(() => layout(report, width, domain), [report, width, domain]);
  const drawMs = useRef<{ max: number; n: number }>({ max: 0, n: 0 });
  const msLabel = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w) setWidth(Math.max(500, Math.floor(w)));
    });
    ro.observe(el);
    const mo = new MutationObserver(() => setThemeTick((t) => t + 1));
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
    return () => {
      ro.disconnect();
      mo.disconnect();
    };
  }, []);

  // d3-zoom on the time axis only: wheel/pinch zooms, drag pans.
  useEffect(() => {
    const c = canvas.current;
    if (!c || !full) return;
    const base = scaleLinear().domain(full).range([GUTTER, width - PAD_RIGHT]);
    const z = d3zoom<HTMLCanvasElement, unknown>()
      .scaleExtent([1, 5000])
      .extent([
        [GUTTER, 0],
        [width - PAD_RIGHT, 1],
      ])
      .translateExtent([
        [GUTTER, 0],
        [width - PAD_RIGHT, 1],
      ])
      .filter((ev: Event) => {
        if (ev.type === "touchstart") return true;
        if (ev.type !== "wheel" && ev.type !== "mousedown") return false;
        const me = ev as MouseEvent;
        return me.button === 0 && me.offsetX >= GUTTER;
      })
      .on("zoom", (ev: D3ZoomEvent<HTMLCanvasElement, unknown>) => {
        if (ev.transform.k <= 1.0001) return setDomain(null);
        setDomain(ev.transform.rescaleX(base).domain() as [number, number]);
      });
    zoomRef.current = z;
    const sel = select(c);
    sel.call(z).on("dblclick.zoom", null);
    return () => {
      sel.on(".zoom", null);
    };
  }, [full, width]);

  /** Move the zoom to show exactly `d` (null = everything). Used by the brush and reset. */
  const applyDomain = useCallback(
    (d: [number, number] | null) => {
      const c = canvas.current;
      const z = zoomRef.current;
      if (!c || !z || !full) return setDomain(d);
      if (!d) {
        select(c).call(z.transform, zoomIdentity);
        setDomain(null);
        return;
      }
      const base = scaleLinear().domain(full).range([GUTTER, width - PAD_RIGHT]);
      const k = (full[1] - full[0]) / Math.max(1, d[1] - d[0]);
      // k·base(d0) + tx = GUTTER puts the domain start at the left edge of the plot.
      const tx = GUTTER - k * base(d[0]);
      select(c).call(z.transform, zoomIdentity.translate(tx, 0).scale(k));
      setDomain(d);
    },
    [full, width],
  );

  useEffect(() => {
    const c = canvas.current;
    if (!c) return;
    const dpr = window.devicePixelRatio || 1;
    c.width = Math.round(l.width * dpr);
    c.height = Math.round(l.height * dpr);
    c.style.width = `${l.width}px`;
    c.style.height = `${l.height}px`;
    const ctx = c.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const t0 = performance.now();
    draw(ctx, l, selected, hover, dig?.x ?? null);
    const ms = performance.now() - t0;
    const d = drawMs.current;
    d.max = Math.max(d.max, ms);
    d.n += 1;
    if (msLabel.current) msLabel.current.textContent = `draw ${ms.toFixed(1)} ms (max ${d.max.toFixed(1)} ms over ${d.n} frames, ${l.rows.length} rows, ${Math.round(l.width)}×${Math.round(l.height)} css px @${dpr}x)`;
  }, [l, selected, hover, dig, themeTick]);

  const pos = (e: React.MouseEvent) => {
    const r = (e.target as HTMLCanvasElement).getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };

  const digInfo =
    dig && dig.x >= GUTTER
      ? l.rows
          .filter((r) => r.scale && (r.scale.time || r === l.rows.find((q) => q.y <= dig.y && dig.y <= q.y + q.h)))
          .map((r) => ({ table: r.t.table, era: eraAt(r, dig.x) }))
      : null;
  const ts = l.timeScale;
  const digValue = dig && ts && dig.x >= GUTTER ? axisLabel(true, ts.lo + ((dig.x - ts.x0) / (ts.x1 - ts.x0)) * (ts.hi - ts.lo)) : null;

  return (
    <div ref={wrap} className="relative w-full">
      <div className="mb-1 flex h-6 items-center gap-2 overflow-hidden whitespace-nowrap text-[11px] text-muted-foreground">
        <ZoomIn className="size-3.5" aria-hidden />
        <span>Scroll to zoom the time axis · drag to pan · brush the overview · double-click to reset</span>
        {domain && ts && (
          <>
            <span className="font-mono text-foreground">
              {axisLabel(true, ts.lo).slice(0, 16)} → {axisLabel(true, ts.hi).slice(0, 16)}
            </span>
            <button className="inline-flex items-center gap-1 rounded border border-border px-1.5 py-0.5 hover:bg-muted" onClick={() => applyDomain(null)}>
              <RotateCcw className="size-3" aria-hidden /> Reset zoom
            </button>
          </>
        )}
      </div>
      <canvas
        ref={canvas}
        role="img"
        aria-label="Era strata per table"
        className={hover && hover.kind !== "table" ? "cursor-pointer" : "cursor-crosshair"}
        onMouseMove={(e) => {
          const p = pos(e);
          setDig(p);
          const h = hitTest(l, p.x, p.y);
          if (!sameHit(h, hover)) setHover(h);
        }}
        onMouseLeave={() => {
          setDig(null);
          setHover(null);
        }}
        onClick={(e) => {
          const p = pos(e);
          onSelect(hitTest(l, p.x, p.y));
        }}
        onDoubleClick={() => applyDomain(null)}
      />
      {full && <Overview report={report} width={l.width} full={full} domain={domain ?? full} onDomain={applyDomain} />}
      <div className="mt-0.5 text-right">
        <span ref={msLabel} className="font-mono text-[10px] text-muted-foreground/70" />
      </div>
      {dig && digInfo && digValue && (
        <div
          className="pointer-events-none absolute z-10 rounded-md border border-border bg-card/95 px-2.5 py-1.5 text-[11px] shadow-md"
          style={{ left: Math.min(dig.x + 12, width - 230), top: TOP + 20 }}
        >
          <div className="mb-0.5 font-mono font-medium">{digValue} UTC</div>
          {digInfo.map((d) => (
            <div key={d.table} className="flex justify-between gap-3">
              <span className="text-muted-foreground">{d.table}</span>
              <span className="font-mono">
                {d.era === null ? "–" : d.era.inTransition ? `transition ${d.era.inTransition}` : `era ${d.era.era + 1}/${d.era.of}`}
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
