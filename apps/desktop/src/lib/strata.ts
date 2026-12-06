// Pure layout and hit-testing for the Dig Site canvas (no DOM), unit-tested.
import type { Boundary, EraReport, Fault, Fossil, TableEras } from "./erasApi";

export const GUTTER = 210;
export const ROW_H = 46;
export const ROW_GAP = 14;
export const TOP = 34;
export const PAD_RIGHT = 16;

export interface Scale {
  lo: number;
  hi: number;
  x0: number;
  x1: number;
  time: boolean;
}

export function x(s: Scale, v: number): number {
  const span = Math.max(1, s.hi - s.lo);
  return s.x0 + ((v - s.lo) / span) * (s.x1 - s.x0);
}

export function inv(s: Scale, px: number): number {
  return s.lo + ((px - s.x0) / Math.max(1, s.x1 - s.x0)) * (s.hi - s.lo);
}

export interface Segment {
  /** Era index within the table (0 = oldest). */
  era: number;
  x0: number;
  x1: number;
}

export interface BoundaryGeom {
  b: Boundary;
  x0: number;
  x1: number;
  /** Line position (middle of the interval). */
  xm: number;
}

export interface RowGeom {
  t: TableEras;
  y: number;
  h: number;
  scale: Scale | null;
  segments: Segment[];
  boundaries: BoundaryGeom[];
  fossils: { f: Fossil; x: number }[];
}

export interface FaultGeom {
  f: Fault;
  x0: number;
  x1: number;
  rows: number[];
}

export interface Layout {
  width: number;
  height: number;
  rows: RowGeom[];
  timeScale: Scale | null;
  faults: FaultGeom[];
}

function extent(t: TableEras): [number, number] | null {
  const first = t.windows[0];
  const last = t.windows[t.windows.length - 1];
  if (!first || !last) return null;
  return [first.lo, last.hi];
}

/** Full time extent of the time-axis tables (µs), or null. */
export function timeExtent(r: EraReport): [number, number] | null {
  const exts = r.tables
    .filter((t) => t.axis && t.axis.kind !== "serial")
    .map(extent)
    .filter((e): e is [number, number] => e !== null);
  if (exts.length === 0) return null;
  return [Math.min(...exts.map((e) => e[0])), Math.max(...exts.map((e) => e[1]))];
}

/**
 * Rows for every table; time-axis tables share one scale so faults line up.
 * `domain` zooms the shared time scale (serial-axis rows keep their full extent).
 */
export function layout(r: EraReport, width: number, domain?: [number, number] | null): Layout {
  const x0 = GUTTER;
  const x1 = Math.max(GUTTER + 50, width - PAD_RIGHT);
  const timeTables = r.tables.filter((t) => t.axis && t.axis.kind !== "serial" && t.windows.length > 0);
  let timeScale: Scale | null = null;
  const full = timeTables.length > 0 ? timeExtent(r) : null;
  if (full) {
    const [lo, hi] = domain ?? full;
    timeScale = { lo, hi, x0, x1, time: true };
  }
  const rows: RowGeom[] = r.tables.map((t, i) => {
    const y = TOP + i * (ROW_H + ROW_GAP);
    const ext = extent(t);
    let scale: Scale | null = null;
    if (ext && t.axis) {
      scale = t.axis.kind === "serial" ? { lo: ext[0], hi: ext[1], x0, x1, time: false } : timeScale;
    }
    const boundaries: BoundaryGeom[] = [];
    const segments: Segment[] = [];
    const fossils: { f: Fossil; x: number }[] = [];
    if (scale && ext) {
      const sorted = [...t.boundaries].sort((a, b) => a.lo - b.lo);
      let start = x(scale, ext[0]);
      sorted.forEach((b, era) => {
        const bx0 = x(scale, b.lo);
        const bx1 = Math.max(bx0, x(scale, b.hi));
        const xm = (bx0 + bx1) / 2;
        boundaries.push({ b, x0: bx0, x1: bx1, xm });
        const segEnd = b.gradual ? bx0 : xm;
        if (segEnd > start) segments.push({ era, x0: start, x1: segEnd });
        start = b.gradual ? bx1 : xm;
      });
      const end = x(scale, ext[1]);
      if (end > start) segments.push({ era: sorted.length, x0: start, x1: end });
      for (const f of t.fossils) fossils.push({ f, x: x(scale, (f.lo + f.hi) / 2) });
    }
    return { t, y, h: ROW_H, scale, segments, boundaries, fossils };
  });
  const faults: FaultGeom[] = [];
  if (timeScale) {
    for (const f of r.faults) {
      // At least 8 px wide so a fault narrowed to hours stays visible.
      const rx0 = x(timeScale, f.lo);
      const rx1 = x(timeScale, f.hi);
      const mid = (rx0 + rx1) / 2;
      const fx0 = Math.min(rx0, mid - 4);
      const fx1 = Math.max(rx1, mid + 4);
      const rowIdx = rows.map((row, i) => (f.tables.includes(row.t.table) ? i : -1)).filter((i) => i >= 0);
      faults.push({ f, x0: fx0, x1: fx1, rows: rowIdx });
    }
  }
  const height = TOP + r.tables.length * (ROW_H + ROW_GAP) + 26;
  return { width, height, rows, timeScale, faults };
}

export type Hit =
  | { kind: "boundary"; table: string; id: string }
  | { kind: "fossil"; table: string; window: number }
  | { kind: "fault"; id: string }
  | { kind: "table"; table: string };

/** What is under a point. Boundaries win over fossils, which win over the row. */
export function hitTest(l: Layout, px: number, py: number): Hit | null {
  for (const fg of l.faults) {
    if (py >= 4 && py <= TOP - 6 && px >= fg.x0 - 8 && px <= fg.x1 + 8) return { kind: "fault", id: fg.f.id };
  }
  for (const row of l.rows) {
    if (py < row.y || py > row.y + row.h) continue;
    for (const bg of row.boundaries) {
      if (px >= Math.min(bg.x0, bg.xm - 5) && px <= Math.max(bg.x1, bg.xm + 5)) {
        return { kind: "boundary", table: row.t.table, id: bg.b.id };
      }
    }
    for (const fo of row.fossils) {
      if (Math.abs(px - fo.x) <= 5) return { kind: "fossil", table: row.t.table, window: fo.f.window };
    }
    return { kind: "table", table: row.t.table };
  }
  return null;
}

/** Which era of a row a pixel falls in (for the dig line), or null. */
export function eraAt(row: RowGeom, px: number): { era: number; of: number; inTransition: string | null } | null {
  if (!row.scale || row.segments.length === 0) return null;
  const of = row.boundaries.length + 1;
  for (const bg of row.boundaries) {
    if (bg.b.gradual && px >= bg.x0 && px <= bg.x1) return { era: -1, of, inTransition: bg.b.id };
  }
  for (const s of row.segments) {
    if (px >= s.x0 && px <= s.x1) return { era: s.era, of, inTransition: null };
  }
  return null;
}

/** Tick values for a time scale: years, or months for short spans. */
export function timeTicks(s: Scale): { v: number; label: string }[] {
  const out: { v: number; label: string }[] = [];
  const lo = new Date(s.lo / 1000);
  const hi = new Date(s.hi / 1000);
  const years = hi.getUTCFullYear() - lo.getUTCFullYear();
  if (years >= 2) {
    for (let y = lo.getUTCFullYear() + 1; y <= hi.getUTCFullYear(); y++) {
      out.push({ v: Date.UTC(y, 0, 1) * 1000, label: String(y) });
    }
  } else {
    const d = new Date(Date.UTC(lo.getUTCFullYear(), lo.getUTCMonth() + 1, 1));
    while (d.getTime() * 1000 < s.hi) {
      out.push({ v: d.getTime() * 1000, label: d.toISOString().slice(0, 7) });
      d.setUTCMonth(d.getUTCMonth() + 1);
    }
  }
  return out.filter((t) => t.v > s.lo && t.v < s.hi);
}

export function axisLabel(time: boolean, v: number): string {
  if (!time) return `#${Math.round(v)}`;
  return new Date(v / 1000).toISOString().slice(0, 16).replace("T", " ");
}
