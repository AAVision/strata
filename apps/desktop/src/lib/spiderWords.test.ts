import { describe, expect, it } from "vitest";
import type { CopyReport, SpiderReport } from "./spiderApi";
import { copySentence, originalVariants, sharePct, totals } from "./spiderWords";

const loc = (t: string, col: string) => ({ schema: "public", table: t, column: col, json_path: [], data_type: "text" });
const copy = (p: Partial<CopyReport>): CopyReport => ({
  location: loc("orders", "customer_email"),
  row_estimate: 100,
  kind: "copy",
  counts: { exact: 80, case: 10, spaces: 5, missing: 5, null: 3 },
  distinct: {},
  sample_hits: 9,
  linked: { via: "orders.user_id → users.id", fk_column: "user_id", counts: { same: 90, different: 4 } },
  elapsed_ms: 1,
  error: null,
  ...p,
});

describe("spider words", () => {
  it("sums only real copies", () => {
    const r = { copies: [copy({}), copy({ kind: "weak", location: loc("notes", "body") }), copy({ location: loc("tickets", "contact"), linked: null })] } as unknown as SpiderReport;
    expect(totals(r)).toEqual({ places: 2, tables: 2, identical: 160, differently: 30, missing: 10, stale: 4 });
  });

  it("describes a copy in one sentence", () => {
    expect(copySentence(copy({}))).toBe("80% identical, 15% written differently, 5% not in the original; 4 disagree with their own row.");
  });

  it("counts the original's own variants", () => {
    expect(originalVariants({ rows: 10, nulls: 0, blanks: 0, distinct: 10, distinct_spaces: 9, distinct_case: 8, distinct_format: 7 })).toBe(3);
  });
});

describe("shares", () => {
  it("never hides a small count or rounds a partial one to 100%", () => {
    expect(sharePct(3120, 1_196_000)).toBe("<1%");
    expect(sharePct(0, 10)).toBe("0%");
    expect(sharePct(9995, 10000)).toBe(">99%");
    expect(sharePct(10, 10)).toBe("100%");
  });
});
