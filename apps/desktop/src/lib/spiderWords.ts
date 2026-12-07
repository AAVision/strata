// Plain words and small pure helpers for the column spider.
import type { CopyReport, Level, SpiderReport } from "./spiderApi";

export const LEVEL: Record<Level, { label: string; hint: string; bar: string; text: string }> = {
  exact: { label: "Identical", hint: "Exactly one of the original's values.", bar: "bg-ok", text: "text-ok" },
  spaces: { label: "Extra spaces", hint: "Same value, with extra spaces or invisible characters.", bar: "bg-yellow-500", text: "text-yellow-600" },
  case: { label: "Different upper/lower case", hint: "Same value, different capital letters.", bar: "bg-orange-500", text: "text-orange-600" },
  format: { label: "Different format", hint: "Same letters and digits, different punctuation (dashes, dots, brackets, spaces inside).", bar: "bg-amber-700", text: "text-amber-700" },
  missing: { label: "Not in the original", hint: "No original value matches, even ignoring spaces, case and format.", bar: "bg-bad", text: "text-bad" },
  empty: { label: "Blank", hint: "Empty, or only spaces.", bar: "bg-muted-foreground/40", text: "text-muted-foreground" },
  null: { label: "No value", hint: "NULL.", bar: "bg-muted-foreground/15", text: "text-muted-foreground" },
};
export const LEVEL_ORDER: Level[] = ["exact", "spaces", "case", "format", "missing", "empty", "null"];

export const LINKED: Record<string, { label: string; tone: "ok" | "warn" | "bad" | "muted" }> = {
  same: { label: "Same as its own row", tone: "ok" },
  spaces: { label: "Same, extra spaces", tone: "warn" },
  case: { label: "Same, different case", tone: "warn" },
  format: { label: "Same, different format", tone: "warn" },
  different: { label: "A different value (stale or edited copy)", tone: "bad" },
  original_empty: { label: "Its row has no original value", tone: "muted" },
  copy_empty: { label: "Blank here", tone: "muted" },
};
export const LINKED_ORDER = ["same", "spaces", "case", "format", "different", "original_empty", "copy_empty"];

export const c = (r: CopyReport, l: Level) => r.counts[l] ?? 0;
export const rows = (r: CopyReport) => LEVEL_ORDER.reduce((a, l) => a + c(r, l), 0);
export const nonBlank = (r: CopyReport) => rows(r) - c(r, "empty") - c(r, "null");
export const differently = (r: CopyReport) => c(r, "spaces") + c(r, "case") + c(r, "format");

export interface Totals {
  places: number;
  tables: number;
  identical: number;
  differently: number;
  missing: number;
  stale: number;
}

export function totals(r: SpiderReport): Totals {
  const real = r.copies.filter((x) => x.kind !== "weak");
  return {
    places: real.length,
    tables: new Set(real.map((x) => `${x.location.schema}.${x.location.table}`)).size,
    identical: real.reduce((a, x) => a + c(x, "exact"), 0),
    differently: real.reduce((a, x) => a + differently(x), 0),
    missing: real.reduce((a, x) => a + c(x, "missing"), 0),
    stale: real.reduce((a, x) => a + (x.linked?.counts.different ?? 0), 0),
  };
}

/** One sentence about a copy, for its row in the list. */
export function copySentence(r: CopyReport): string {
  const nb = nonBlank(r);
  if (r.error) return r.error;
  if (nb === 0) return "Only blanks here.";
  const pct = (n: number) => sharePct(n, nb);
  const parts = [`${pct(c(r, "exact"))} identical`];
  if (differently(r)) parts.push(`${pct(differently(r))} written differently`);
  if (c(r, "missing")) parts.push(`${pct(c(r, "missing"))} not in the original`);
  const stale = r.linked?.counts.different ?? 0;
  return `${parts.join(", ")}${stale ? `; ${stale.toLocaleString("en")} disagree with their own row` : ""}.`;
}

/** The original's own inconsistency: values that are the same once spaces, case and format are ignored. */
export function originalVariants(p: SpiderReport["profile"]): number {
  return p ? Math.max(0, p.distinct - p.distinct_format) : 0;
}

/** A share as a percentage that never rounds a non-zero count to 0% or a partial one to 100%. */
export function sharePct(n: number, of: number): string {
  if (of <= 0) return "";
  const p = (n / of) * 100;
  if (n > 0 && p < 1) return "<1%";
  if (n < of && p > 99) return ">99%";
  return `${Math.round(p)}%`;
}
