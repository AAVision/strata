import { describe, expect, it } from "vitest";
import { cardSize } from "./SchemaMap";

describe("schema map card size", () => {
  it("keeps short names at the minimum width", () => {
    expect(cardSize("orders", "shop")).toEqual({ w: 200, h: 74 });
  });

  it("widens the card so a long name fits on one line", () => {
    const name = "customer_subscription_events";
    const { w, h } = cardSize(name, "public");
    expect(w).toBeGreaterThanOrEqual(24 + name.length * 7.6 - 1);
    expect(h).toBe(74);
  });

  it("wraps very long names and makes the card taller instead of cutting them", () => {
    const { w, h } = cardSize("tenant_billing_subscription_payment_attempt_history_2024_archive", "billing");
    expect(w).toBe(380);
    expect(h).toBeGreaterThan(74);
  });
});
