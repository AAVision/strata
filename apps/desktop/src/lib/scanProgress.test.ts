import { describe, expect, it } from "vitest";
import type { ScanProgress } from "./erasApi";
import { applyEvent, etaSeconds, fraction, initialScan } from "./scanProgress";

type Ev = ScanProgress extends infer T ? (T extends ScanProgress ? Omit<T, "scan_id"> : never) : never;
const ev = (p: Ev) => ({ scan_id: "s", ...p }) as ScanProgress;

describe("scan progress", () => {
  it("walks the phases and counts tables", () => {
    let s = initialScan();
    expect(fraction(s)).toBeNull();
    s = applyEvent(s, ev({ type: "phase", phase: "sample" }));
    s = applyEvent(s, ev({ type: "table_started", table: "a", index: 0, total: 2 }));
    s = applyEvent(s, ev({ type: "table_started", table: "b", index: 1, total: 2 }));
    s = applyEvent(s, ev({ type: "windows", table: "a", done: 5, total: 10 }));
    expect(s.active.map((a) => a.table)).toEqual(["a", "b"]);
    expect(fraction(s)).toBeCloseTo(0.25);
    s = applyEvent(s, ev({ type: "table_done", table: "a", boundaries: 2, skipped: null }));
    s = applyEvent(s, ev({ type: "table_done", table: "b", boundaries: 0, skipped: "no axis" }));
    expect(s.done).toBe(2);
    expect(s.changes).toBe(2);
    expect(s.skipped).toBe(1);
    expect(s.finished[0]?.table).toBe("b");
    s = applyEvent(s, ev({ type: "phase", phase: "compare" }));
    expect(fraction(s)).toBe(1);
  });

  it("never moves the phase backwards", () => {
    let s = applyEvent(initialScan(), ev({ type: "phase", phase: "compare" }));
    s = applyEvent(s, ev({ type: "phase", phase: "sample" }));
    expect(s.phase).toBe("compare");
  });

  it("estimates time left from the pace so far only", () => {
    let s = applyEvent(initialScan(), ev({ type: "table_started", table: "a", index: 0, total: 4 }));
    expect(etaSeconds(s, 10)).toBeNull();
    s = applyEvent(s, ev({ type: "table_done", table: "a", boundaries: 0, skipped: null }));
    expect(etaSeconds(s, 10)).toBe(30);
  });
});
