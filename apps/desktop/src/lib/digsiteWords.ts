// Plain-language wording for Dig Site results, for readers who do not know
// the statistics behind them. Says what changed, never why.
import type { Boundary, Feature, FeatureChange, Sensitivity } from "./erasApi";

/** What a feature change means, as the end of "the column …". */
export const FEATURE_PLAIN: Record<Feature, string> = {
  values: "started holding a different mix of values",
  shapes: "changed how it is written",
  nulls: "changed how often it is empty",
  whitespace: "changed its spacing (extra or missing spaces)",
  encoding: "changed how often it has non-English characters",
  magnitude: "holds numbers of a different size",
  json_keys: "has different JSON fields",
};

export const BAND_PLAIN: Record<Boundary["band"], { label: string; hint: string }> = {
  high: { label: "very likely real", hint: "Strong, lasting difference in many sampled rows." },
  medium: { label: "likely real", hint: "Clear difference, but on fewer rows or fewer columns." },
  low: { label: "worth a look", hint: "Weak signal. Check it before relying on it." },
};

export const SENS_PLAIN: Record<Sensitivity, string> = {
  conservative: "Shows only changes it is sure about. Best first scan.",
  balanced: "A middle ground: a few more changes, a few more false alarms.",
  sensitive: "Finds small changes too, but some will be noise.",
};

export function shortTable(t: string): string {
  return t.split(".").pop() ?? t;
}

/** "2023-03-14" from an axis label, or the label itself when it is not a date. */
export function day(label: string): string {
  return /^\d{4}-\d{2}-\d{2}/.test(label) ? label.slice(0, 10) : label;
}

export function when(b: Pick<Boundary, "lo_label" | "hi_label" | "gradual">): string {
  const lo = day(b.lo_label);
  const hi = day(b.hi_label);
  if (lo === hi) return `on ${lo}`;
  return b.gradual ? `gradually between ${lo} and ${hi}` : `between ${lo} and ${hi}`;
}

/** One line per change: "`status` started holding a different mix of values". */
export function changeLine(c: Pick<FeatureChange, "column" | "feature">): string {
  return `${c.column} ${FEATURE_PLAIN[c.feature]}`;
}

/** The whole boundary in one sentence; a column that changed in several ways is named once. */
export function describeBoundary(table: string, b: Boundary): string {
  const byColumn = new Map<string, string[]>();
  for (const c of b.changes) byColumn.set(c.column, [...(byColumn.get(c.column) ?? []), FEATURE_PLAIN[c.feature]]);
  const cols = [...byColumn.entries()];
  const lines = cols.slice(0, 2).map(([col, what]) => `${col} ${what.join(" and ")}`);
  const more = cols.length > 2 ? ` (and ${cols.length - 2} more column${cols.length - 2 === 1 ? "" : "s"})` : "";
  const what = lines.length ? `${lines.join("; ")}${more}` : `${b.columns.join(", ")} changed`;
  return `In ${shortTable(table)}, ${when(b)}: ${what}.`;
}

/** Skip reasons from the engine, said simply. */
export function skipPlain(reason: string): string {
  if (/no index starts with axis column/.test(reason)) return "its time column has no index, so sampling it would be slow";
  if (/scan failed/.test(reason)) return "reading it failed";
  if (/axis|time|created|timestamp|uuid/i.test(reason)) return "no column tells when each row was created";
  return reason;
}

// ------------------------------------------------ values, without codes ----

/** A value the scan stored only as a keyed hash (`#3fa2b1c0`). */
export function isHashLabel(label: string): boolean {
  return /^#[0-9a-f]{8}$/.test(label);
}

/** What each kind of comparison is about, for a section title. */
export const FEATURE_TITLE: Record<Feature, string> = {
  values: "Which values are used",
  shapes: "How the values are written",
  nulls: "How often it is empty",
  whitespace: "Extra spaces",
  encoding: "Non-English characters",
  magnitude: "How big the numbers are",
  json_keys: "Which fields the JSON has",
};

/**
 * A format pattern turned into an example: `Aa9-9` → `Abc123-123`.
 * Letters become abc/ABC, digit runs 123; punctuation stays.
 */
export function shapeExample(shape: string): string {
  if (shape.startsWith("json:")) {
    const t = shape.slice(5);
    return t === "unparsed" ? "broken JSON" : `JSON ${t}`;
  }
  if (shape === "") return "(empty text)";
  let out = "";
  for (const ch of shape) {
    if (ch === "9") out += "123";
    else if (ch === "a") out += "abc";
    else if (ch === "A") out += "ABC";
    else if (ch === "?") out += "é";
    else if (ch === "_") out += "↵";
    else out += ch;
  }
  return out;
}

const MAG_WORDS: Record<number, string> = {
  0: "single digits (1–9)",
  1: "tens (10–99)",
  2: "hundreds",
  3: "thousands",
  4: "tens of thousands",
  5: "hundreds of thousands",
  6: "millions",
  7: "tens of millions",
  8: "hundreds of millions",
  9: "billions",
};

export function magnitudeWords(label: string): string {
  if (label === "0") return "zero";
  if (label === "not a number") return "not a number";
  const m = /^10\^(-?\d+)$/.exec(label);
  if (!m) return label;
  const b = Number(m[1]);
  if (b < 0) return "fractions below 1";
  return MAG_WORDS[b] ?? "very large numbers";
}

/**
 * A share's label in plain words. `revealed` maps hash labels to the real
 * values looked up live; `order` numbers values that stay hidden.
 */
export function plainLabel(f: Feature, label: string, revealed: Record<string, string> = {}, order = 0): { text: string; quoted: boolean; muted: boolean } {
  if (label === "(other)") return { text: "everything else", quoted: false, muted: true };
  switch (f) {
    case "values": {
      if (isHashLabel(label)) {
        const v = revealed[label];
        return v !== undefined
          ? { text: v === "" ? "(empty text)" : v, quoted: v !== "", muted: false }
          : { text: `a value Strata keeps private (${order + 1})`, quoted: false, muted: true };
      }
      return { text: label, quoted: true, muted: false };
    }
    case "shapes":
      return { text: `written like ${shapeExample(label)}`, quoted: false, muted: false };
    case "nulls":
      return { text: label === "null" ? "empty (no value)" : "filled in", quoted: false, muted: false };
    case "whitespace":
      return { text: label === "clean" ? "no extra spaces" : "has extra spaces", quoted: false, muted: false };
    case "encoding":
      return { text: label === "ASCII" ? "only plain English letters" : "has non-English characters", quoted: false, muted: false };
    case "magnitude":
      return { text: magnitudeWords(label), quoted: false, muted: false };
    case "json_keys": {
      const parts = label.split(".").map((p) => (isHashLabel(p) ? "(a private field name)" : p));
      return { text: `has the field ${parts.join(" → ")}`, quoted: false, muted: false };
    }
  }
}

/** Kinds of columns, said simply. */
export function columnKindPlain(cls: string): string {
  switch (cls) {
    case "categorical":
      return "a short list of choices (like a status)";
    case "free_text":
      return "free text";
    case "identifier_like":
      return "ids or codes";
    case "json":
      return "JSON data";
    case "sequential":
      return "always growing (like a counter)";
    case "constant":
      return "always the same value";
    default:
      return cls.replace("_", " ");
  }
}
