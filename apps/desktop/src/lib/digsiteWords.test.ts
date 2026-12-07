import { describe, expect, it } from "vitest";
import type { Boundary, FeatureChange } from "./erasApi";
import { describeBoundary, skipPlain, when } from "./digsiteWords";

const change = (p: Partial<FeatureChange>): FeatureChange => ({
  column: "status",
  feature: "values",
  effect: 0.4,
  p: 0,
  q_adj: 0,
  persistence: 1,
  gradual: false,
  before: [],
  after: [],
  note: "",
  n_before: 100,
  n_after: 100,
  ...p,
});

const boundary = (p: Partial<Boundary>): Boundary => ({
  id: "B1",
  first_window: 3,
  last_window: 4,
  lo: 0,
  hi: 1,
  lo_label: "2023-03-14 10:00:00",
  hi_label: "2023-03-14 18:00:00",
  gradual: false,
  refined: true,
  refine_queries: 4,
  confidence: 0.9,
  band: "high",
  columns: ["status"],
  changes: [change({})],
  ...p,
});

describe("digsite words", () => {
  it("says a same-day change as one date", () => {
    expect(when(boundary({}))).toBe("on 2023-03-14");
  });

  it("says a gradual change as a range", () => {
    expect(when(boundary({ gradual: true, hi_label: "2023-05-01 00:00:00" }))).toBe("gradually between 2023-03-14 and 2023-05-01");
  });

  it("describes a boundary in plain words and counts the rest", () => {
    const b = boundary({
      changes: [change({}), change({ column: "currency", feature: "nulls" }), change({ column: "note", feature: "whitespace" })],
    });
    expect(describeBoundary("shop.orders", b)).toBe(
      "In orders, on 2023-03-14: status started holding a different mix of values; currency changed how often it is empty (and 1 more column).",
    );
  });

  it("names a column once when it changed in two ways", () => {
    const b = boundary({ changes: [change({}), change({ feature: "shapes" })] });
    expect(describeBoundary("orders", b)).toBe(
      "In orders, on 2023-03-14: status started holding a different mix of values and changed how it is written.",
    );
  });

  it("simplifies skip reasons", () => {
    expect(skipPlain("no index starts with axis column created_at: sampled mode needs index range probes")).toMatch(/no index/);
    expect(skipPlain("no timestamp, uuidv7 or serial axis")).toMatch(/no column tells when/);
  });
});

import { magnitudeWords, plainLabel, shapeExample } from "./digsiteWords";

describe("values without codes", () => {
  it("turns formats into examples", () => {
    expect(shapeExample("Aa a")).toBe("ABCabc abc");
    expect(shapeExample("9-9-9")).toBe("123-123-123");
    expect(shapeExample("a@a.a")).toBe("abc@abc.abc");
    expect(shapeExample("json:object")).toBe("JSON object");
  });

  it("shows revealed values and hides the rest without hex", () => {
    expect(plainLabel("values", "#3fa2b1c0", { "#3fa2b1c0": "paid" }).text).toBe("paid");
    const hidden = plainLabel("values", "#00000001", {}, 1);
    expect(hidden.text).not.toMatch(/#|[0-9a-f]{8}/);
    expect(plainLabel("values", "(other)").text).toBe("everything else");
    expect(plainLabel("json_keys", "customer.#0000abcd").text).toBe("has the field customer → (a private field name)");
  });

  it("says number sizes in words", () => {
    expect(magnitudeWords("10^3")).toBe("thousands");
    expect(magnitudeWords("10^-2")).toBe("fractions below 1");
  });
});
