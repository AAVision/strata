// Plain-language labels and small pure helpers for the Migrate tab.
import type { Action, Candidate, Category, Location, Profile } from "./migrateApi";

export function locId(l: Location): string {
  const base = `${l.schema}.${l.table}.${l.column}`;
  return l.json_path.length ? `${base}#${l.json_path.join(".")}` : base;
}

/** "users.email" or "events.payload → customer.email" (schema shown only when not public). */
export function locLabel(l: Location): string {
  const t = l.schema === "public" ? l.table : `${l.schema}.${l.table}`;
  return l.json_path.length ? `${t}.${l.column} → ${l.json_path.join(".")}` : `${t}.${l.column}`;
}

export type Group = "clean" | "fixable" | "person" | "empty";

export const CATEGORY: Record<Category, { label: string; group: Group; hint: string }> = {
  clean: { label: "Already clean", group: "clean", hint: "Exactly the cleaned form already." },
  fix_case: { label: "Upper-case letters", group: "fixable", hint: "Jane@Example.com becomes jane@example.com." },
  fix_space: { label: "Extra spaces", group: "fixable", hint: "Spaces (or no-break spaces) before or after the address are removed." },
  fix_invisible: { label: "Invisible characters", group: "fixable", hint: "Zero-width spaces or a byte-order mark, often from copy and paste." },
  fix_name: { label: "Name and address", group: "fixable", hint: "Jane Doe <jane@x.com> keeps only jane@x.com." },
  fix_mailto: { label: "mailto: prefix", group: "fixable", hint: "mailto:jane@x.com becomes jane@x.com." },
  multiple: { label: "Two or more addresses", group: "person", hint: "One field holds several addresses. A person decides which one to keep." },
  invalid: { label: "Not a valid address", group: "person", hint: "Still not an address after cleaning (typos, placeholders like N/A, non-English characters)." },
  empty: { label: "Blank", group: "empty", hint: "Empty, or only spaces." },
  null: { label: "No value (NULL)", group: "empty", hint: "No value stored." },
};

export const CATEGORY_ORDER: Category[] = ["clean", "fix_case", "fix_space", "fix_invisible", "fix_name", "fix_mailto", "multiple", "invalid", "empty", "null"];

export function groups(p: Profile): Record<Group, number> {
  const out: Record<Group, number> = { clean: 0, fixable: 0, person: 0, empty: 0 };
  for (const c of CATEGORY_ORDER) out[CATEGORY[c].group] += p.counts[c] ?? 0;
  return out;
}

export const ACTION: Record<Action, { label: string; hint: string }> = {
  normalize: { label: "Clean in place", hint: "Keep this column, but store the cleaned address." },
  link: { label: "Link by address", hint: "Add a column that points to the target row with the same address." },
  compare: { label: "Compare (already linked)", hint: "This table already references the target. Compare the two, and optionally fill empty target addresses from it." },
  ignore: { label: "Leave alone", hint: "Not part of this migration." },
};

/**
 * The column Strata proposes as the single source of truth: a plain column
 * named exactly like an email, in the table with the most rows, preferring
 * tables that look like people or accounts.
 */
export function proposeTarget(cands: Candidate[]): Location | null {
  const plain = cands.filter((c) => c.location.json_path.length === 0);
  if (plain.length === 0) return null;
  const score = (c: Candidate) => {
    const col = c.location.column.toLowerCase();
    const t = c.location.table.toLowerCase();
    let s = 0;
    if (col === "email" || col === "email_address") s += 4;
    if (/^(users?|accounts?|customers?|members?|people|persons?|contacts?|profiles?)$/.test(t)) s += 3;
    if (c.suggested) s += 2;
    return s * 1e12 + Math.max(0, c.row_estimate);
  };
  return [...plain].sort((a, b) => score(b) - score(a))[0]?.location ?? null;
}

export function fmt(n: number | null | undefined): string {
  return n == null ? "–" : Math.round(n).toLocaleString("en");
}
