import { describe, expect, it } from "vitest";
import type { Biography, Linked } from "./seanceApi";
import { bioMarkdown, buildStory, healthHeadline, rowFindings, rowTitle } from "./seanceStory";

const link = (p: Partial<Linked>): Linked => ({
  relation: "parent",
  table: "shop.customers",
  via: "orders_customer_id_fkey",
  key: "5",
  exists: true,
  xmin: null,
  same_xmin: false,
  axis_column: null,
  axis_value: null,
  status: "OBSERVED",
  ...p,
});

const bio = (p: Partial<Biography>): Biography => ({
  table: "shop.orders",
  pk: [["id", "1042"]],
  found: true,
  fields: [],
  xmin: "100",
  commit_ts: null,
  commit_ts_note: "",
  reliability: null,
  links: [],
  not_checked: [],
  mates: [],
  siblings: [],
  eras: [],
  timeline: [],
  claims: [],
  limits: [],
  mentions: [],
  stats: { queries: 3, millis: 12, truncated: [] },
  ...p,
});

describe("buildStory", () => {
  it("summarises a found row in plain sentences", () => {
    const b = bio({
      timeline: [{ at: "2024-03-02T10:00:00Z", at_us: 1, label: "row created (created_at)", status: "OBSERVED", source: "column" }],
      links: [
        link({}),
        link({ relation: "parent", table: "shop.coupons", key: "77", exists: false, via: "orders_coupon_id_fkey" }),
        ...Array.from({ length: 3 }, (_, i) => link({ relation: "child", table: "shop.order_items", key: String(i) })),
      ],
      mentions: [
        { source_id: "cw", event_id: "a", ts_ms: Date.UTC(2024, 2, 2), level: "INFO", preview: "x", via: "order_id", weak_id: false },
        { source_id: "cw", event_id: "b", ts_ms: Date.UTC(2024, 2, 3), level: "ERROR", preview: "y", via: "order_id", weak_id: false },
      ],
    });
    const text = buildStory(b, 50).map((l) => `${l.tone}: ${l.text}`);
    expect(rowTitle(b)).toBe("orders 1042");
    expect(text[0]).toBe("ok: The row exists in shop.orders.");
    expect(text).toContain("info: Earliest known time: 2024-03-02 10:00 (row created (created_at)).");
    expect(text).toContain("ok: Belongs to customers 5.");
    expect(text.some((t) => t.startsWith("bad: Points to coupons 77, which does not exist"))).toBe(true);
    expect(text).toContain("ok: Has 3 order_items row(s).");
    expect(text.some((t) => t.startsWith("warn: Mentioned in 2 log line(s), 1 of them errors"))).toBe(true);
  });

  it("says 'at least' at the child cap and explains a missing row seen in logs", () => {
    const capped = bio({ links: Array.from({ length: 50 }, (_, i) => link({ relation: "child", table: "shop.order_items", key: String(i) })) });
    expect(buildStory(capped, 50).map((l) => l.text)).toContain("Has at least 50 order_items row(s).");
    const missing = bio({
      found: false,
      mentions: [{ source_id: "cw", event_id: "a", ts_ms: 0, level: null, preview: "", via: "order_id", weak_id: false }],
    });
    const s = buildStory(missing);
    expect(s[0]?.tone).toBe("bad");
    expect(s[1]?.text).toMatch(/Yet 1 log line\(s\) mention it/);
  });
});

describe("row health", () => {
  it("merges the health check with what the biography shows, worst first", () => {
    const b = bio({
      links: [link({ table: "shop.coupons", key: "77", exists: false })],
      fields: [{ name: "status", data_type: "text", masked: "PAID | x", is_null: false, sensitive: false }],
    });
    const f = rowFindings(b, {
      found: true,
      findings: [{ level: "warn", column: "status", title: "status = “PAID ” is not one of the usual values", detail: "…" }],
      columns_checked: 5,
      columns_with_stats: 5,
      notes: [],
      queries: 2,
    });
    expect(f.map((x) => x.level)).toEqual(["bad", "warn"]);
    expect(healthHeadline(f)).toEqual({ tone: "bad", text: "1 thing looks wrong and 1 is unusual." });
    expect(healthHeadline([])).toEqual({ tone: "ok", text: "Nothing looks wrong with this row." });
    const md = bioMarkdown(b, f, buildStory(b));
    expect(md).toContain("# orders 1042");
    expect(md).toContain("**Wrong:** Points to coupons 77");
    expect(md).toContain("| status | PAID \\| x |");
  });
});
