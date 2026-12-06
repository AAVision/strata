import { useEffect, useMemo, useRef, useState } from "react";
import type { EraReport } from "@/lib/erasApi";
import { GUTTER, TOP, type Hit, type Layout, axisLabel, eraAt, hitTest, layout, timeTicks, x } from "@/lib/strata";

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
  ctx.clearRect(0, 0, l.width, l.height);
  ctx.font = "11px ui-sans-serif, system-ui, sans-serif";
  ctx.textBaseline = "middle";

  // Time ticks across the top and faint grid lines.
  if (l.timeScale) {
    ctx.fillStyle = muted;
    ctx.strokeStyle = border;
    ctx.lineWidth = 1;
    for (const t of timeTicks(l.timeScale)) {
      const px = Math.round(x(l.timeScale, t.v)) + 0.5;
      ctx.beginPath();
      ctx.moveTo(px, TOP - 4);
      ctx.lineTo(px, l.height - 22);
      ctx.globalAlpha = 0.5;
      ctx.stroke();
      ctx.globalAlpha = 1;
      ctx.fillText(t.label, px + 3, l.height - 12);
    }
  }

  // Faults: translucent band behind member rows, tab at the top.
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
    // Label gutter.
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
    ctx.font = "11px ui-sans-serif, system-ui, sans-serif";

    if (!row.scale) {
      ctx.strokeStyle = border;
      ctx.setLineDash([4, 4]);
      ctx.strokeRect(GUTTER + 0.5, row.y + 0.5, l.width - GUTTER - 16, row.h);
      ctx.setLineDash([]);
      ctx.fillStyle = muted;
      ctx.fillText(row.t.skipped ?? "not computable", GUTTER + 10, row.y + row.h / 2, l.width - GUTTER - 40);
      continue;
    }
    for (const s of row.segments) {
      ctx.fillStyle = eraColor(s.era, dark);
      ctx.fillRect(s.x0, row.y, s.x1 - s.x0, row.h);
    }
    // Gradual transitions: hatched.
    for (const bg of row.boundaries) {
      if (!bg.b.gradual) continue;
      ctx.save();
      ctx.beginPath();
      ctx.rect(bg.x0, row.y, Math.max(2, bg.x1 - bg.x0), row.h);
      ctx.clip();
      ctx.strokeStyle = dark ? "#8f7a5c" : "#9c7f55";
      ctx.lineWidth = 1;
      for (let k = bg.x0 - row.h; k < bg.x1 + row.h; k += 6) {
        ctx.beginPath();
        ctx.moveTo(k, row.y + row.h);
        ctx.lineTo(k + row.h, row.y);
        ctx.stroke();
      }
      ctx.restore();
    }
    // Boundaries: solid (abrupt) or dashed (gradual).
    for (const bg of row.boundaries) {
      const sel = selected?.kind === "boundary" && selected.table === row.t.table && selected.id === bg.b.id;
      const hov = hover?.kind === "boundary" && hover.table === row.t.table && hover.id === bg.b.id;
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
    // Fossils.
    for (const fo of row.fossils) {
      const sel = selected?.kind === "fossil" && selected.table === row.t.table && selected.window === fo.f.window;
      ctx.fillStyle = sel ? accent : css("--observed");
      ctx.beginPath();
      ctx.arc(fo.x, row.y + row.h - 9, sel ? 4.5 : 3.2, 0, Math.PI * 2);
      ctx.fill();
    }
  }

  // Dig line.
  if (digX !== null && digX >= GUTTER) {
    ctx.strokeStyle = accent;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(Math.round(digX) + 0.5, TOP - 6);
    ctx.lineTo(Math.round(digX) + 0.5, l.height - 22);
    ctx.stroke();
  }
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
  const [width, setWidth] = useState(900);
  const [hover, setHover] = useState<Hit | null>(null);
  const [dig, setDig] = useState<{ x: number; y: number } | null>(null);
  const [themeTick, setThemeTick] = useState(0);
  const drawMs = useRef<{ last: number; max: number; n: number }>({ last: 0, max: 0, n: 0 });
  const msLabel = useRef<HTMLSpanElement>(null);
  const l = useMemo(() => layout(report, width), [report, width]);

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
    d.last = ms;
    d.max = Math.max(d.max, ms);
    d.n += 1;
    // Written directly to the DOM so measuring does not cause another render.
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
  const digValue = dig && l.timeScale && dig.x >= GUTTER ? axisLabel(true, l.timeScale.lo + ((dig.x - l.timeScale.x0) / (l.timeScale.x1 - l.timeScale.x0)) * (l.timeScale.hi - l.timeScale.lo)) : null;

  return (
    <div ref={wrap} className="relative w-full">
      <span ref={msLabel} className="absolute right-0 -top-1 font-mono text-[10px] text-muted-foreground/70" />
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
      />
      {dig && digInfo && digValue && (
        <div
          className="pointer-events-none absolute z-10 rounded-md border border-border bg-card/95 px-2.5 py-1.5 text-[11px] shadow-md"
          style={{ left: Math.min(dig.x + 12, width - 230), top: TOP }}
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
