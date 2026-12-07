import { describe, expect, it } from "vitest";
import type { Candidate, Location } from "./migrateApi";
import { groups, locId, locLabel, proposeTarget } from "./migrateWords";

const loc = (table: string, column: string, path: string[] = []): Location => ({ schema: "public", table, column, json_path: path, data_type: "text" });
const cand = (l: Location, rows: number, suggested = true): Candidate => ({
  location: l,
  found_by: ["name"],
  sampled: 10,
  looks_like: 10,
  row_estimate: rows,
  suggested,
  note: null,
});

describe("migrate words", () => {
  it("names locations", () => {
    expect(locId(loc("events", "payload", ["customer", "email"]))).toBe("public.events.payload#customer.email");
    expect(locLabel(loc("events", "payload", ["customer", "email"]))).toBe("events.payload → customer.email");
    expect(locLabel({ ...loc("users", "email"), schema: "auth" })).toBe("auth.users.email");
  });

  it("proposes users.email over bigger but less likely columns", () => {
    const t = proposeTarget([cand(loc("orders", "customer_email"), 5_000_000), cand(loc("users", "email"), 20_000), cand(loc("events", "payload", ["email"]), 9e9)]);
    expect(t && locId(t)).toBe("public.users.email");
  });

  it("groups categories", () => {
    const g = groups({ location: loc("users", "email"), total: 10, counts: { clean: 5, fix_case: 2, fix_space: 1, invalid: 1, null: 1 }, elapsed_ms: 1 });
    expect(g).toEqual({ clean: 5, fixable: 3, person: 1, empty: 1 });
  });
});
