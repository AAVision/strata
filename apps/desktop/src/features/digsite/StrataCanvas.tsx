import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { brushX, type BrushBehavior, type D3BrushEvent } from "d3-brush";
import { scaleLinear, scaleTime } from "d3-scale";
import { select } from "d3-selection";
import { zoom as d3zoom, zoomIdentity, type D3ZoomEvent, type ZoomBehavior } from "d3-zoom";
import { RotateCcw, ZoomIn } from "lucide-react";
import type { EraReport } from "@/lib/erasApi";
import { GUTTER, PAD_RIGHT, TOP, type Hit, type Layout, axisLabel, eraAt, hitTest, layout, timeExtent } from "@/lib/strata";

/*
 * Performance: two stacked canvases.
 *  - base: strata, labels, boundaries, faults. Redrawn only when the layout,
 *    selection, size or theme changes.
 *  - overlay: dig line and hover highlight. Redrawn on pointer moves, at most
 *    once per animation frame, without React re-renders (refs + direct DOM).
 * Colours are read from CSS once per theme, and the canvas backing store is
 * resized only when its pixel size changes.
 */

interface Palette {
  dark: boolean;
  fg: string;
  muted: string;
  border: string;
  accent: string;
  inferred: string;
  observed: string;
  hatch: string;
  faultText: string;
  eras: string[];
}

function palette(): Palette {
  const st = getComputedStyle(document.documentElement);
  const v = (n: string) => st.getPropertyValue(n).trim() || "#888";
  const dark = document.documentElement.classList.contains("dark");
  return {
    dark,
    fg: v("--foreground"),
    muted: v("--muted-foreground"),
    border: v("--border"),
    accent: v("--accent"),
    inferred: v("--inferred"),
    observed: v("--observed"),
    hatch: dark ? "#8f7a5c" : "#9c7f55",
    faultText: dark ? "#151412" : "#ffffff",
    // Earthy layers, alternating light/dark so adjacent eras always contrast.
    eras: dark
      ? ["#4a3f31", "#6b5940", "#55493a", "#7a6447", "#40372c", "#866f4f"]
      : ["#e2d3b4", "#c9ab7c", "#d8c19a", "#b38e5d", "#e8dcc4", "#a27c4f"],
  };
}

const FONT = "ui-sans-serif, system-ui, sans-serif";

/**
 * Run `cb` on the next animation frame, or after 40 ms if no frame comes
 * (some WebKit setups throttle or stop requestAnimationFrame). Returns a cancel function.
 */
function nextFrame(cb: () => void): () => void {
  let done = false;
  const run = () => {
    if (done) return;
    done = true;
    cancelAnimationFrame(raf);
    window.clearTimeout(timer);
    cb();
  };
  const raf = requestAnimationFrame(run);
  const timer = window.setTimeout(run, 40);
  return () => {
    done = true;
    cancelAnimationFrame(raf);
    window.clearTimeout(timer);
  };
}

/** Size a canvas for `w`×`h` CSS px; touches the backing store only when it changes. */
function fit(c: HTMLCanvasElement, w: number, h: number): CanvasRenderingContext2D | null {
  const dpr = window.devicePixelRatio || 1;
  const pw = Math.round(w * dpr);
  const ph = Math.round(h * dpr);
  if (c.width !== pw || c.height !== ph) {
    c.width = pw;
    c.height = ph;
    c.style.width = `${w}px`;
    c.style.height = `${h}px`;
  }
  const ctx = c.getContext("2d");
  ctx?.setTransform(dpr, 0, 0, dpr, 0, 0);
  return ctx;
}

function drawBase(ctx: CanvasRenderingContext2D, l: Layout, selected: Hit | null, p: Palette) {
  const plotR = l.width - PAD_RIGHT;
  ctx.clearRect(0, 0, l.width, l.height);
  ctx.textBaseline = "middle";

  // d3 time ticks and faint grid lines.
  if (l.timeScale) {
    const ts = scaleTime()
      .domain([new Date(l.timeScale.lo / 1000), new Date(l.timeScale.hi / 1000)])
      .range([l.timeScale.x0, l.timeScale.x1]);
    const fmt = ts.tickFormat();
    ctx.font = `11px ${FONT}`;
    ctx.strokeStyle = p.border;
    ctx.fillStyle = p.muted;
    ctx.lineWidth = 1;
    ctx.globalAlpha = 0.5;
    ctx.beginPath();
    const ticks = ts.ticks(Math.max(3, Math.floor((plotR - GUTTER) / 110)));
    for (const t of ticks) {
      const px = Math.round(ts(t)) + 0.5;
      ctx.moveTo(px, TOP - 4);
      ctx.lineTo(px, l.height - 22);
    }
    ctx.stroke();
    ctx.globalAlpha = 1;
    for (const t of ticks) ctx.fillText(fmt(t), Math.round(ts(t)) + 3, l.height - 12);
  }

  // Gutter labels (not clipped).
  for (const row of l.rows) {
    const selRow = selected && selected.kind !== "fault" && selected.table === row.t.table;
    ctx.fillStyle = selRow ? p.fg : p.muted;
    ctx.font = selRow ? `600 12px ${FONT}` : `12px ${FONT}`;
    ctx.fillText(row.t.table, 12, row.y + 14, GUTTER - 24);
    ctx.font = "10px ui-monospace, monospace";
    ctx.fillStyle = p.muted;
    const sub = row.t.skipped
      ? "skipped"
      : row.t.axis
        ? `${row.t.axis.column}${row.t.axis.kind === "serial" ? " (positions)" : row.t.axis.kind === "uuidv7" ? " (UUIDv7)" : ""} · ${row.t.boundaries.length} change${row.t.boundaries.length === 1 ? "" : "s"}`
        : "no time column";
    ctx.fillText(sub, 12, row.y + 31, GUTTER - 24);
  }

  ctx.save();
  ctx.beginPath();
  ctx.rect(GUTTER, 0, plotR - GUTTER, l.height);
  ctx.clip();
  ctx.font = `11px ${FONT}`;

  for (const fg of l.faults) {
    const sel = selected?.kind === "fault" && selected.id === fg.f.id;
    const col = fg.f.is_fault ? p.inferred : p.muted;
    ctx.fillStyle = col;
    ctx.globalAlpha = sel ? 0.35 : 0.2;
    for (const ri of fg.rows) {
      const r = l.rows[ri];
      if (r) ctx.fillRect(fg.x0 - 3, r.y - 5, fg.x1 - fg.x0 + 6, r.h + 10);
    }
    ctx.globalAlpha = 1;
    ctx.fillRect(fg.x0 - 3, 6, Math.max(fg.x1 - fg.x0 + 6, 22), 16);
    ctx.fillStyle = p.faultText;
    ctx.fillText(fg.f.id, fg.x0, 14);
  }

  for (const row of l.rows) {
    if (!row.scale) {
      ctx.strokeStyle = p.border;
      ctx.setLineDash([4, 4]);
      ctx.strokeRect(GUTTER + 0.5, row.y + 0.5, plotR - GUTTER, row.h);
      ctx.setLineDash([]);
      ctx.fillStyle = p.muted;
      ctx.fillText(row.t.skipped ?? "not computable", GUTTER + 10, row.y + row.h / 2, plotR - GUTTER - 20);
      continue;
    }
    for (const s of row.segments) {
      const a = Math.max(s.x0, GUTTER - 2);
      const b = Math.min(s.x1, plotR + 2);
      if (b <= a) continue;
      ctx.fillStyle = p.eras[s.era % p.eras.length] ?? "#c9ab7c";
      ctx.fillRect(a, row.y, b - a, row.h);
    }
    // Gradual ramps: hatching, only over the visible part.
    for (const bg of row.boundaries) {
      if (!bg.b.gradual) continue;
      const a = Math.max(bg.x0, GUTTER);
      const b = Math.min(bg.x1, plotR);
      if (b <= a && bg.x1 - bg.x0 > 2) continue;
      ctx.save();
      ctx.beginPath();
      ctx.rect(bg.x0, row.y, Math.max(2, bg.x1 - bg.x0), row.h);
      ctx.clip();
      ctx.strokeStyle = p.hatch;
      ctx.lineWidth = 1;
      ctx.beginPath();
      for (let k = a - row.h; k < b + row.h; k += 6) {
        ctx.moveTo(k, row.y + row.h);
        ctx.lineTo(k + row.h, row.y);
      }
      ctx.stroke();
      ctx.restore();
    }
    for (const bg of row.boundaries) {
      if (bg.xm < GUTTER - 10 || bg.xm > plotR + 10) continue;
      const sel = selected?.kind === "boundary" && selected.table === row.t.table && selected.id === bg.b.id;
      if (!bg.b.gradual && bg.x1 - bg.x0 > 6) {
        ctx.fillStyle = sel ? p.accent : p.fg;
        ctx.globalAlpha = 0.15;
        ctx.fillRect(bg.x0, row.y, bg.x1 - bg.x0, row.h);
        ctx.globalAlpha = 1;
      }
      ctx.strokeStyle = sel ? p.accent : p.fg;
      ctx.lineWidth = sel ? 3 : 1.75;
      ctx.globalAlpha = bg.b.band === "low" ? 0.55 : 1;
      if (bg.b.gradual) ctx.setLineDash([5, 4]);
      const px = Math.round(bg.xm) + 0.5;
      ctx.beginPath();
      ctx.moveTo(px, row.y - 4);
      ctx.lineTo(px, row.y + row.h + 4);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.globalAlpha = 1;
      ctx.fillStyle = sel ? p.accent : p.fg;
      ctx.font = `600 10px ${FONT}`;
      ctx.fillText(bg.b.id, px + 4, row.y + 9);
      ctx.font = `11px ${FONT}`;
    }
    for (const fo of row.fossils) {
      if (fo.x < GUTTER || fo.x > plotR) continue;
      const sel = selected?.kind === "fossil" && selected.table === row.t.table && selected.window === fo.f.window;
      ctx.fillStyle = sel ? p.accent : p.observed;
      ctx.beginPath();
      ctx.arc(fo.x, row.y + row.h - 9, sel ? 4.5 : 3.2, 0, Math.PI * 2);
      ctx.fill();
    }
  }
  ctx.restore();
}

/** Overlay: dig line plus a highlight on the hovered boundary or fossil. */
function drawOverlay(ctx: CanvasRenderingContext2D, l: Layout, hover: Hit | null, digX: number | null, p: Palette) {
  ctx.clearRect(0, 0, l.width, l.height);
  const plotR = l.width - PAD_RIGHT;
  if (hover?.kind === "boundary") {
    const row = l.rows.find((r) => r.t.table === hover.table);
    const bg = row?.boundaries.find((b) => b.b.id === hover.id);
    if (row && bg) {
      ctx.strokeStyle = p.accent;
      ctx.lineWidth = 2.5;
      const px = Math.round(bg.xm) + 0.5;
      ctx.beginPath();
      ctx.moveTo(px, row.y - 6);
      ctx.lineTo(px, row.y + row.h + 6);
      ctx.stroke();
    }
  }
  if (digX !== null && digX >= GUTTER && digX <= plotR) {
    ctx.strokeStyle = p.accent;
    ctx.lineWidth = 1;
    ctx.globalAlpha = 0.8;
    ctx.beginPath();
    ctx.moveTo(Math.round(digX) + 0.5, TOP - 6);
    ctx.lineTo(Math.round(digX) + 0.5, l.height - 22);
    ctx.stroke();
    ctx.globalAlpha = 1;
  }
}

function sameHit(a: Hit | null, b: Hit | null): boolean {
  if (a === b) return true;
  if (!a || !b || a.kind !== b.kind) return false;
  return JSON.stringify(a) === JSON.stringify(b);
}

/** Overview strip: every boundary, plus a brush for the visible range. Memoised: never re-renders on hover. */
const Overview = memo(function Overview({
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

  useEffect(() => {
    const el = g.current;
    const b = brushRef.current;
    if (!el || !b) return;
    const isFull = domain[0] <= full[0] && domain[1] >= full[1];
    select(el).call(b.move, isFull ? null : [sx(domain[0]), sx(domain[1])]);
  }, [domain, full, sx]);

  const ticks = useMemo(() => {
    const out: { x: number; gradual: boolean }[] = [];
    for (const t of report.tables) {
      if (!t.axis || t.axis.kind === "serial") continue;
      for (const b of t.boundaries) out.push({ x: sx((b.lo + b.hi) / 2), gradual: b.gradual });
    }
    return out;
  }, [report, sx]);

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
});

export const StrataCanvas = memo(function StrataCanvas({
  report,
  selected,
  onSelect,
}: {
  report: EraReport;
  selected: Hit | null;
  onSelect: (h: Hit | null) => void;
}) {
  const wrap = useRef<HTMLDivElement>(null);
  const base = useRef<HTMLCanvasElement>(null);
  const overlay = useRef<HTMLCanvasElement>(null);
  const tip = useRef<HTMLDivElement>(null);
  const msLabel = useRef<HTMLSpanElement>(null);
  const zoomRef = useRef<ZoomBehavior<HTMLCanvasElement, unknown> | null>(null);
  const [width, setWidth] = useState(900);
  const [themeTick, setThemeTick] = useState(0);
  const full = useMemo(() => timeExtent(report), [report]);
  const [domain, setDomain] = useState<[number, number] | null>(null);
  const l = useMemo(() => layout(report, width, domain), [report, width, domain]);
  // Colours are re-read only when the theme class changes.
  const pal = useMemo(() => (themeTick >= 0 ? palette() : palette()), [themeTick]);

  // Latest values for the pointer handlers (no re-render on move).
  const live = useRef({ l, pal, hover: null as Hit | null, pointer: null as { x: number; y: number } | null, cancel: null as (() => void) | null });
  live.current.l = l;
  live.current.pal = pal;
  const drawStats = useRef({ max: 0, n: 0 });

  useEffect(() => {
    const el = wrap.current;
    if (!el) return;
    let t = 0;
    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (!w) return;
      window.clearTimeout(t);
      t = window.setTimeout(() => setWidth(Math.max(500, Math.floor(w))), 60); // debounce resize
    });
    ro.observe(el);
    const mo = new MutationObserver(() => setThemeTick((n) => n + 1));
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
    return () => {
      window.clearTimeout(t);
      ro.disconnect();
      mo.disconnect();
    };
  }, []);

  // Base layer: only when layout, selection or theme changes.
  useEffect(() => {
    const c = base.current;
    if (!c) return;
    const ctx = fit(c, l.width, l.height);
    if (!ctx) return;
    const t0 = performance.now();
    drawBase(ctx, l, selected, pal);
    const ms = performance.now() - t0;
    const d = drawStats.current;
    d.max = Math.max(d.max, ms);
    d.n += 1;
    if (msLabel.current) msLabel.current.textContent = `draw ${ms.toFixed(1)} ms (max ${d.max.toFixed(1)} ms over ${d.n} redraws, ${l.rows.length} rows)`;
    const o = overlay.current;
    if (o) fit(o, l.width, l.height);
  }, [l, selected, pal]);

  const paintOverlay = useCallback(() => {
    const s = live.current;
    s.cancel = null;
    const o = overlay.current;
    const ctx = o?.getContext("2d");
    if (!o || !ctx) return;
    const dpr = window.devicePixelRatio || 1;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    drawOverlay(ctx, s.l, s.hover, s.pointer?.x ?? null, s.pal);
    // Tooltip, built with DOM nodes (no HTML strings).
    const el = tip.current;
    if (!el) return;
    const p = s.pointer;
    const ts = s.l.timeScale;
    if (!p || !ts || p.x < GUTTER || p.x > s.l.width - PAD_RIGHT) {
      el.style.display = "none";
      return;
    }
    const value = axisLabel(true, ts.lo + ((p.x - ts.x0) / (ts.x1 - ts.x0)) * (ts.hi - ts.lo));
    const under = s.l.rows.find((r) => r.y <= p.y && p.y <= r.y + r.h);
    const lines: [string, string][] = [];
    for (const r of s.l.rows) {
      if (!r.scale || !(r.scale.time || r === under)) continue;
      const e = eraAt(r, p.x);
      lines.push([r.t.table, e === null ? "–" : e.inTransition ? `transition ${e.inTransition}` : `era ${e.era + 1} of ${e.of}`]);
      if (lines.length >= 12) break;
    }
    el.replaceChildren();
    const head = document.createElement("div");
    head.className = "mb-0.5 font-mono font-medium";
    head.textContent = `${value} UTC`;
    el.append(head);
    for (const [t, e] of lines) {
      const row = document.createElement("div");
      row.className = "flex justify-between gap-3";
      const a = document.createElement("span");
      a.className = "text-muted-foreground";
      a.textContent = t;
      const b = document.createElement("span");
      b.className = "font-mono";
      b.textContent = e;
      row.append(a, b);
      el.append(row);
    }
    el.style.display = "block";
    el.style.left = `${Math.min(p.x + 14, s.l.width - 240)}px`;
    el.style.top = `${Math.max(TOP, p.y - 10)}px`;
  }, []);

  const schedule = useCallback(() => {
    const s = live.current;
    if (!s.cancel) s.cancel = nextFrame(paintOverlay);
  }, [paintOverlay]);

  // Repaint the overlay when the layout changes under a still pointer.
  useEffect(() => schedule(), [l, schedule]);
  useEffect(() => () => live.current.cancel?.(), []);

  // d3-zoom on the time axis: wheel/pinch zooms, drag pans. Domain updates are coalesced per frame.
  useEffect(() => {
    const c = overlay.current;
    if (!c || !full) return;
    const scale = scaleLinear().domain(full).range([GUTTER, width - PAD_RIGHT]);
    let pending: [number, number] | null | undefined;
    let cancelFrame: (() => void) | null = null;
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
        pending = ev.transform.k <= 1.0001 ? null : (ev.transform.rescaleX(scale).domain() as [number, number]);
        if (!cancelFrame)
          cancelFrame = nextFrame(() => {
            cancelFrame = null;
            if (pending !== undefined) setDomain(pending);
            pending = undefined;
          });
      });
    zoomRef.current = z;
    const sel = select(c);
    sel.call(z).on("dblclick.zoom", null);
    return () => {
      cancelFrame?.();
      sel.on(".zoom", null);
    };
  }, [full, width]);

  const applyDomain = useCallback(
    (d: [number, number] | null) => {
      const c = overlay.current;
      const z = zoomRef.current;
      if (!c || !z || !full) return setDomain(d);
      if (!d) {
        select(c).call(z.transform, zoomIdentity);
        setDomain(null);
        return;
      }
      const scale = scaleLinear().domain(full).range([GUTTER, width - PAD_RIGHT]);
      const k = (full[1] - full[0]) / Math.max(1, d[1] - d[0]);
      select(c).call(z.transform, zoomIdentity.translate(GUTTER - k * scale(d[0]), 0).scale(k));
      setDomain(d);
    },
    [full, width],
  );

  const pos = (e: React.MouseEvent) => {
    const r = e.currentTarget.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };

  const ts = l.timeScale;
  return (
    <div ref={wrap} className="relative w-full">
      <div className="mb-1 flex h-6 items-center gap-2 overflow-hidden whitespace-nowrap text-[11px] text-muted-foreground">
        <ZoomIn className="size-3.5" aria-hidden />
        <span>Scroll to zoom · drag to pan · drag on the overview to pick a range · double-click to reset</span>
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
      <div className="relative" style={{ width: l.width, height: l.height }}>
        <canvas ref={base} className="absolute left-0 top-0" aria-hidden />
        <canvas
          ref={overlay}
          role="img"
          aria-label="Era strata per table: click a change for details"
          className="absolute left-0 top-0 cursor-crosshair"
          onMouseMove={(e) => {
            const s = live.current;
            const p = pos(e);
            s.pointer = p;
            const h = hitTest(s.l, p.x, p.y);
            if (!sameHit(h, s.hover)) {
              s.hover = h;
              e.currentTarget.style.cursor = h && h.kind !== "table" ? "pointer" : "crosshair";
            }
            schedule();
          }}
          onMouseLeave={() => {
            live.current.pointer = null;
            live.current.hover = null;
            schedule();
          }}
          onClick={(e) => {
            const p = pos(e);
            onSelect(hitTest(live.current.l, p.x, p.y));
          }}
          onDoubleClick={() => applyDomain(null)}
        />
        <div
          ref={tip}
          className="pointer-events-none absolute z-10 hidden min-w-48 rounded-md border border-border bg-card/95 px-2.5 py-1.5 text-[11px] shadow-md"
        />
      </div>
      {full && <Overview report={report} width={l.width} full={full} domain={domain ?? full} onDomain={applyDomain} />}
      <div className="mt-0.5 text-right">
        <span ref={msLabel} className="font-mono text-[10px] text-muted-foreground/70" />
      </div>
    </div>
  );
});
