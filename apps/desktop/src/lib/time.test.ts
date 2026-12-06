import { describe, expect, it } from "vitest";
import { ago, formatDuration, formatUsd, fromLocalInput, toLocalInput } from "./time";

describe("time helpers", () => {
  it("ago", () => {
    const now = 1_000_000_000_000;
    expect(ago(now - 5_000, now)).toBe("5s ago");
    expect(ago(now - 5 * 60_000, now)).toBe("5m ago");
    expect(ago(now - 3 * 3_600_000, now)).toBe("3h ago");
    expect(ago(now - 4 * 86_400_000, now)).toBe("4d ago");
  });
  it("round-trips datetime-local inputs to the minute", () => {
    const t = new Date(2026, 11, 6, 14, 3).getTime();
    expect(fromLocalInput(toLocalInput(t))).toBe(t);
    expect(fromLocalInput("garbage")).toBeNull();
  });
  it("formats durations and money", () => {
    expect(formatDuration(450)).toBe("450 ms");
    expect(formatDuration(2500)).toBe("2.5 s");
    expect(formatDuration(125_000)).toBe("2m 5s");
    expect(formatUsd(0.004)).toBe("<$0.01");
    expect(formatUsd(1.234)).toBe("$1.23");
    expect(formatUsd(null)).toBe("?");
  });
});
