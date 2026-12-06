import { Home } from "lucide-react";
import { describe, expect, it } from "vitest";
import { filterCommands, type Command } from "./CommandPalette";

const cmd = (id: string, label: string, group = "Go to", keywords?: string): Command => ({ id, label, group, keywords, icon: Home, run: () => undefined });

const all = [
  cmd("a", "Query log files"),
  cmd("b", "Query Grafana Loki", "Go to", "logql"),
  cmd("c", "Demo: Dig Site", "Demo", "eras"),
  cmd("d", "Connect to prod-replica", "Saved connections"),
];

describe("filterCommands", () => {
  it("returns everything for an empty query", () => {
    expect(filterCommands(all, "  ").map((c) => c.id)).toEqual(["a", "b", "c", "d"]);
  });
  it("requires every word and matches keywords and groups", () => {
    expect(filterCommands(all, "query loki").map((c) => c.id)).toEqual(["b"]);
    expect(filterCommands(all, "logql").map((c) => c.id)).toEqual(["b"]);
    expect(filterCommands(all, "eras").map((c) => c.id)).toEqual(["c"]);
    expect(filterCommands(all, "saved prod").map((c) => c.id)).toEqual(["d"]);
  });
  it("ranks label-prefix matches first", () => {
    expect(filterCommands(all, "demo").map((c) => c.id)).toEqual(["c"]);
    expect(filterCommands(all, "con").map((c) => c.id)[0]).toBe("d");
  });
});
