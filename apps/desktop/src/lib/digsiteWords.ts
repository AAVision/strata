// Plain-language wording for Dig Site results, for readers who do not know
// the statistics behind them. Says what changed, never why.
import type { Boundary, Feature, FeatureChange, Sensitivity } from "./erasApi";

/** What a feature change means, as the end of "the column …". */
export const FEATURE_PLAIN: Record<Feature, string> = {
  values: "started holding a different mix of values",
  shapes: "changed format (for example a new date or id style)",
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
