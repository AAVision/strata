import { describe, expect, it } from "vitest";
import type { Linked } from "./seanceApi";
import { MAX_PER_TABLE, satellites } from "./satellites";

const link = (relation: Linked["relation"], table: string, key: string, extra: Partial<Linked> = {}): Linked => ({
  relation,
  table,
  via: "fk",
  key,
  exists: true,
  xmin: "1",
  same_xmin: false,
  axis_column: null,
  axis_value: null,
  status: relation.startsWith("implicit") ? "INFERRED" : "OBSERVED",
  ...extra,
});

describe("satellites", () => {
  it("puts parents left, children right, caps each table and centres the row", () => {
    const links = [
      link("parent", "shop.customers", "7"),
      link("parent", "shop.x", "9", { exists: false }),
      ...Array.from({ length: 10 }, (_, i) => link("child", "shop.order_items", String(i), { same_xmin: i === 0 })),
      link("implicit_child", "shop.notes", "3"),
    ];
    const s = satellites(links, 800);
    const left = s.nodes.filter((n) => n.side === "left");
    const right = s.nodes.filter((n) => n.side === "right");
    expect(left).toHaveLength(2);
    expect(left.find((n) => n.label === "shop.x")?.missing).toBe(true);
    expect(right.filter((n) => n.label === "shop.order_items")).toHaveLength(MAX_PER_TABLE + 1);
    expect(right.find((n) => n.hidden > 0)?.hidden).toBe(10 - MAX_PER_TABLE);
    expect(right.find((n) => n.label === "shop.notes")?.inferred).toBe(true);
    expect(right.some((n) => n.mate)).toBe(true);
    expect(s.centre.x).toBe(400);
    const ys = right.map((n) => n.y);
    expect(Math.min(...ys)).toBeGreaterThan(0);
    expect(Math.max(...ys)).toBeLessThan(s.height);
  });
});
