import { describe, expect, it } from "vitest";
import type { EraReport, TableEras } from "./erasApi";
import { GUTTER, eraAt, hitTest, layout, timeTicks } from "./strata";

const DAY = 86_400_000_000;
const T0 = Date.UTC(2020, 0, 1) * 1000;

function table(name: string, kind: "timestamp" | "serial", bounds: { lo: number; hi: number; gradual?: boolean }[]): TableEras {
  return {
    table: name,
    axis: { column: "created_at", kind, reasons: [], indexed: true, user_selected: false },
    skipped: null,
    windows: Array.from({ length: 10 }, (_, i) => ({ lo: T0 + i * 10 * DAY, hi: T0 + (i + 1) * 10 * DAY, rows: 100 })),
    columns: [],
    boundaries: bounds.map((b, i) => ({
      id: `B${i + 1}`,
      first_window: 0,
      last_window: 0,
      lo: b.lo,
      hi: b.hi,
      lo_label: "",
      hi_label: "",
      gradual: b.gradual ?? false,
      refined: false,
      refine_queries: 0,
      confidence: 0.9,
      band: "high",
      columns: ["c"],
      changes: [],
    })),
    fossils: [],
    plan_from_stats: false,
    sampled_rows: 1000,
    notes: [],
  };
}

function report(tables: TableEras[]): EraReport {
  return {
    report_version: 1,
    tool_version: "0",
    source: "test",
    generated_at: "",
    options: { params: { sensitivity: "conservative", k: 4, q: 0.01, min_effect: 0.25 } },
    tables,
    faults: [
      { id: "F1", lo: T0 + 50 * DAY, hi: T0 + 51 * DAY, lo_label: "", hi_label: "", tables: ["a", "b"], members: [], chance: 0.01, is_fault: true, confidence: 0.99 },
    ],
    claims: [],
    caveats: [],
  };
}

describe("strata layout", () => {
  const r = report([
    table("a", "timestamp", [{ lo: T0 + 50 * DAY, hi: T0 + 51 * DAY }]),
    table("b", "timestamp", [{ lo: T0 + 30 * DAY, hi: T0 + 60 * DAY, gradual: true }]),
    table("c", "serial", []),
  ]);
  const l = layout(r, 1210);
  const row = (i: number) => {
    const x = l.rows[i];
    if (!x) throw new Error(`no row ${i}`);
    return x;
  };
  const bnd = (i: number) => {
    const b = row(i).boundaries[0];
    if (!b) throw new Error(`no boundary in row ${i}`);
    return b;
  };

  it("shares one time scale and splits eras at boundaries", () => {
    expect(row(0).scale).toBe(l.timeScale);
    expect(row(2).scale?.time).toBe(false);
    expect(row(0).segments.map((s) => s.era)).toEqual([0, 1]);
    // Abrupt boundary halfway along a 100-day extent → x ≈ middle of the plot area.
    expect(bnd(0).xm).toBeGreaterThan(GUTTER + 490);
    expect(bnd(0).xm).toBeLessThan(GUTTER + 510);
    // Gradual: no era fill inside the transition.
    const g = bnd(1);
    expect(row(1).segments[0]?.x1).toBeCloseTo(g.x0);
    expect(row(1).segments[1]?.x0).toBeCloseTo(g.x1);
    expect(l.faults[0]?.rows).toEqual([0, 1]);
  });

  it("hit-tests boundaries, faults and rows; reports eras for the dig line", () => {
    const bx = bnd(0).xm;
    expect(hitTest(l, bx + 2, row(0).y + 10)).toEqual({ kind: "boundary", table: "a", id: "B1" });
    expect(hitTest(l, GUTTER + 20, row(0).y + 10)).toEqual({ kind: "table", table: "a" });
    expect(hitTest(l, l.faults[0]?.x0 ?? 0, 15)).toEqual({ kind: "fault", id: "F1" });
    expect(eraAt(row(0), GUTTER + 20)).toEqual({ era: 0, of: 2, inTransition: null });
    const g = bnd(1);
    expect(eraAt(row(1), (g.x0 + g.x1) / 2)?.inTransition).toBe("B1");
  });

  it("ticks months for short spans", () => {
    const t = timeTicks(l.timeScale!);
    expect(t[0]?.label).toBe("2020-02");
  });
});
