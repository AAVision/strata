// Folds Dig Site progress events into what the loader shows. Pure, so it can
// be tested without Tauri. Every number here comes from a real event.
import type { ScanPhase, ScanProgress } from "./erasApi";

export interface ActiveTable {
  table: string;
  done: number;
  total: number;
}

export interface FinishedTable {
  table: string;
  boundaries: number;
  skipped: string | null;
}

export interface ScanState {
  phase: ScanPhase;
  total: number;
  done: number;
  /** Tables being sampled right now (two run in parallel on a database). */
  active: ActiveTable[];
  /** Newest first. */
  finished: FinishedTable[];
  changes: number;
  skipped: number;
}

export const PHASES: ScanPhase[] = ["catalog", "sample", "compare", "save"];

export function initialScan(): ScanState {
  return { phase: "catalog", total: 0, done: 0, active: [], finished: [], changes: 0, skipped: 0 };
}

export function applyEvent(s: ScanState, p: ScanProgress): ScanState {
  switch (p.type) {
    case "phase":
      // Phases only move forward; a late event never sends the steps back.
      return PHASES.indexOf(p.phase) >= PHASES.indexOf(s.phase) ? { ...s, phase: p.phase } : s;
    case "table_started":
      return {
        ...s,
        phase: s.phase === "catalog" ? "sample" : s.phase,
        total: p.total,
        active: [...s.active.filter((a) => a.table !== p.table), { table: p.table, done: 0, total: 0 }],
      };
    case "windows": {
      const known = s.active.some((a) => a.table === p.table);
      const next = { table: p.table, done: p.done, total: p.total };
      return { ...s, active: known ? s.active.map((a) => (a.table === p.table ? next : a)) : [...s.active, next] };
    }
    case "table_done":
      return {
        ...s,
        done: s.done + 1,
        active: s.active.filter((a) => a.table !== p.table),
        finished: [{ table: p.table, boundaries: p.boundaries, skipped: p.skipped }, ...s.finished],
        changes: s.changes + p.boundaries,
        skipped: s.skipped + (p.skipped ? 1 : 0),
      };
  }
}

/**
 * Overall fraction done: finished tables plus the partial windows of tables in
 * flight. Null while the total is unknown (reading the catalog).
 */
export function fraction(s: ScanState): number | null {
  if (s.phase === "compare" || s.phase === "save") return 1;
  if (s.total === 0) return null;
  const partial = s.active.reduce((acc, a) => acc + (a.total > 0 ? a.done / a.total : 0), 0);
  return Math.min(1, (s.done + partial) / s.total);
}

/** Remaining seconds from the pace so far; null until there is a pace to go on. */
export function etaSeconds(s: ScanState, elapsedSec: number): number | null {
  const f = fraction(s);
  if (f === null || f < 0.05 || f >= 1 || elapsedSec < 2) return null;
  return Math.round((elapsedSec / f) * (1 - f));
}

export function clock(sec: number): string {
  const m = Math.floor(sec / 60);
  const r = Math.floor(sec % 60);
  return `${m}:${r.toString().padStart(2, "0")}`;
}
