import { describe, expect, it } from "vitest";
import { formatBytes, formatRows, matchesFilter } from "./utils";
import { computeRange } from "./virtual";

describe("formatRows", () => {
  it("handles never-analyzed tables", () => expect(formatRows(-1)).toBe("never analyzed"));
  it("prints small counts exactly", () => expect(formatRows(1234)).toBe("1,234"));
  it("compacts large counts", () => expect(formatRows(2_500_000)).toBe("2.5M"));
});

describe("formatBytes", () => {
  it("formats", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(8192)).toBe("8.0 KB");
    expect(formatBytes(5 * 1024 ** 3)).toBe("5.0 GB");
  });
});

describe("matchesFilter", () => {
  it("requires every term", () => {
    expect(matchesFilter("shop.order_items", "shop items")).toBe(true);
    expect(matchesFilter("shop.order_items", "shop pay")).toBe(false);
    expect(matchesFilter("anything", "   ")).toBe(true);
  });
});

describe("computeRange", () => {
  it("returns an empty range for empty lists", () => {
    expect(computeRange(0, 28, 0, 500)).toEqual({ start: 0, end: 0, offsetTop: 0, totalHeight: 0 });
  });
  it("covers the viewport with overscan", () => {
    const r = computeRange(10_000, 28, 2800, 560, 8);
    expect(r.start).toBe(92);
    expect(r.end).toBe(100 + 21 + 8);
    expect(r.offsetTop).toBe(92 * 28);
    expect(r.totalHeight).toBe(280_000);
  });
  it("clamps at the end", () => {
    const r = computeRange(50, 28, 10_000, 560);
    expect(r.end).toBe(50);
  });
});
