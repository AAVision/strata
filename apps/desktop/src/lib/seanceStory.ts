// Plain-language summary of a Séance biography: what a person would want to
// know first, in sentences, with the evidence kept in the tabs below.
import type { Biography, CheckUp, Finding, Linked, Reliability } from "./seanceApi";

export type Tone = "ok" | "warn" | "bad" | "info";
export type StoryTab = "health" | "overview" | "connections" | "logs" | "data" | "details";

export interface StoryLine {
  tone: Tone;
  text: string;
  /** Where the evidence for this line is. */
  tab?: StoryTab;
}

export const RELIABILITY_TEXT: Record<Reliability["class"], { label: string; tone: Tone; explain: string }> = {
  USABLE: {
    label: "Transaction hints reliable",
    tone: "ok",
    explain: "PostgreSQL's transaction id for this row (xmin) can be compared with its neighbours, so “written together with” hints are meaningful.",
  },
  REWRITTEN_POSSIBLE: {
    label: "Row may have been updated",
    tone: "warn",
    explain: "The row's transaction id may come from a later UPDATE rather than its creation, so “written together with” hints may describe that update.",
  },
  BULK_LOADED: {
    label: "Looks bulk-loaded",
    tone: "warn",
    explain: "Many neighbouring rows share the same transaction id, as after an import or a bulk insert, so transaction hints say little about this row.",
  },
  HORIZON_OLD: {
    label: "Too old for transaction hints",
    tone: "info",
    explain: "PostgreSQL has frozen this row's transaction id (normal for old rows), so it cannot be compared with others.",
  },
};

const isParent = (l: Linked) => l.relation === "parent" || l.relation === "implicit_parent";
const isChild = (l: Linked) => l.relation === "child" || l.relation === "implicit_child";
const short = (t: string) => t.split(".").pop() ?? t;
const day = (s: string | null | undefined) => (s ? s.replace("T", " ").slice(0, 16) : null);

export function rowTitle(bio: Biography): string {
  return `${short(bio.table)} ${bio.pk.map(([, v]) => v).join(", ")}`;
}

export function buildStory(bio: Biography, childCap = Infinity): StoryLine[] {
  const out: StoryLine[] = [];
  const mentions = bio.mentions ?? [];

  if (!bio.found) {
    out.push({ tone: "bad", text: `No row with ${bio.pk.map(([k, v]) => `${k} = ${v}`).join(", ")} exists in ${bio.table}.` });
    if (mentions.length > 0) {
      out.push({
        tone: "warn",
        text: `Yet ${mentions.length} log line(s) mention it (first ${day(new Date(mentions[0]?.ts_ms ?? 0).toISOString())}). It may have been deleted, never committed, or written elsewhere.`,
        tab: "logs",
      });
    }
    return out;
  }

  out.push({ tone: "ok", text: `The row exists in ${bio.table}.` });

  const timed = bio.timeline.filter((e) => e.at);
  if (timed.length > 0) {
    const first = timed[0];
    if (first) out.push({ tone: "info", text: `Earliest known time: ${day(first.at)} (${first.label}).`, tab: "overview" });
  }
  if (bio.commit_ts) out.push({ tone: "info", text: `Last written (committed) at ${day(bio.commit_ts)}.`, tab: "details" });

  for (const l of bio.links.filter(isParent)) {
    if (l.exists) {
      out.push({ tone: "ok", text: `Belongs to ${short(l.table)} ${l.key}${l.relation === "implicit_parent" ? " (guessed from the column name)" : ""}.`, tab: "connections" });
    } else {
      out.push({ tone: "bad", text: `Points to ${short(l.table)} ${l.key}, which does not exist (orphaned reference via ${l.via}).`, tab: "connections" });
    }
  }

  const children = new Map<string, { n: number; missing: number; implicit: boolean }>();
  for (const l of bio.links.filter(isChild)) {
    const c = children.get(l.table) ?? { n: 0, missing: 0, implicit: false };
    if (l.exists) c.n += 1;
    else c.missing += 1;
    c.implicit ||= l.relation === "implicit_child";
    children.set(l.table, c);
  }
  for (const [table, c] of children) {
    const many = c.n >= childCap ? `at least ${c.n}` : `${c.n}`;
    out.push({ tone: "ok", text: `Has ${many} ${short(table)} row(s)${c.implicit ? " (linked by column name, no constraint)" : ""}.`, tab: "connections" });
  }

  for (const s of bio.siblings.filter((s) => s.suspicious)) {
    out.push({ tone: "warn", text: s.reason, tab: "details" });
  }

  const rel = bio.reliability;
  const mates = bio.links.filter((l) => l.same_xmin);
  if (rel?.class === "USABLE" && mates.length > 0) {
    out.push({
      tone: "info",
      text: `Written in the same transaction as ${mates.length} linked row(s): ${mates
        .slice(0, 3)
        .map((m) => `${short(m.table)} ${m.key}`)
        .join(", ")}${mates.length > 3 ? ", …" : ""}.`,
      tab: "connections",
    });
  }

  for (const e of bio.eras) {
    const violates = e.convention.startsWith("violates");
    out.push({
      tone: violates ? "warn" : "info",
      text: `Written ${e.side === "inside" ? "during" : e.side} the ${e.table === bio.table ? "" : short(e.table) + " "}change ${e.boundary} (around ${e.lo_label.slice(0, 10)})${violates ? `, but its data follows the ${e.side === "before" ? "newer" : "older"} pattern` : ""}${e.note ? `: ${e.note}` : "."}`,
      tab: "details",
    });
  }

  if (mentions.length > 0) {
    const errors = mentions.filter((m) => m.level && /^(error|fatal)$/i.test(m.level)).length;
    out.push({
      tone: errors > 0 ? "warn" : "info",
      text: `Mentioned in ${mentions.length} log line(s)${errors ? `, ${errors} of them errors` : ""}, from ${day(new Date(mentions[0]?.ts_ms ?? 0).toISOString())} to ${day(new Date(mentions[mentions.length - 1]?.ts_ms ?? 0).toISOString())}.`,
      tab: "logs",
    });
  }

  if (bio.not_checked.length > 0) {
    out.push({ tone: "info", text: `${bio.not_checked.length} related table(s) were not checked, to avoid slow unindexed lookups.`, tab: "details" });
  }
  if (rel && rel.class !== "USABLE") out.push({ tone: RELIABILITY_TEXT[rel.class].tone, text: RELIABILITY_TEXT[rel.class].explain, tab: "details" });
  return out;
}

// ------------------------------------------------------------ health ----

export interface RowFinding extends Finding {
  /** Where the evidence is, for findings derived from the biography. */
  tab?: StoryTab;
}

const LEVEL_ORDER = { bad: 0, warn: 1, info: 2 } as const;

/**
 * Everything that looks wrong or unusual about the row: the backend health
 * check (values against the table's statistics) plus what the biography
 * already shows (broken links, missing usual related rows, era conflicts).
 */
export function rowFindings(bio: Biography, check: CheckUp | null): RowFinding[] {
  const out: RowFinding[] = [...(check?.findings ?? [])];
  for (const l of bio.links.filter(isParent)) {
    if (!l.exists) {
      out.push({
        level: "bad",
        column: l.via,
        title: `Points to ${short(l.table)} ${l.key}, which does not exist`,
        detail: "A broken link (an orphan): whatever reads this row and follows the link will find nothing.",
        tab: "connections",
      });
    }
  }
  for (const s of bio.siblings.filter((x) => x.suspicious)) {
    out.push({
      level: "warn",
      column: null,
      title: `Has no ${short(s.child_table)} rows, unlike almost every similar row`,
      detail: `${Math.round(s.rate * 100)}% of comparable rows have at least one.`,
      tab: "details",
    });
  }
  for (const e of bio.eras.filter((x) => x.convention.startsWith("violates"))) {
    out.push({
      level: "warn",
      column: e.column,
      title: `Looks like a row from ${e.side === "before" ? "after" : "before"} the change around ${e.lo_label.slice(0, 10)}`,
      detail: `It was created ${e.side} that change, but ${e.column ? `its ${e.column}` : "its data"} follows the ${e.side === "before" ? "newer" : "older"} habit. Often a backfill or a manual edit.`,
      tab: "details",
    });
  }
  return out.sort((a, b) => LEVEL_ORDER[a.level] - LEVEL_ORDER[b.level]);
}

export function healthHeadline(f: RowFinding[]): { tone: Tone; text: string } {
  const bad = f.filter((x) => x.level === "bad").length;
  const warn = f.filter((x) => x.level === "warn").length;
  if (bad === 0 && warn === 0) return { tone: "ok", text: f.length ? "Nothing looks wrong. A few things are good to know." : "Nothing looks wrong with this row." };
  const parts = [bad ? `${bad} thing${bad === 1 ? "" : "s"} look${bad === 1 ? "s" : ""} wrong` : "", warn ? `${warn} ${warn === 1 ? "is" : "are"} unusual` : ""].filter(Boolean);
  return { tone: bad ? "bad" : "warn", text: `${parts.join(" and ")}.` };
}

/** The row's story as Markdown, for a ticket or a chat. Values stay masked. */
export function bioMarkdown(bio: Biography, findings: RowFinding[], story: StoryLine[]): string {
  const lines: string[] = [`# ${rowTitle(bio)}`, "", `Table \`${bio.table}\`, key ${bio.pk.map(([k, v]) => `\`${k} = ${v}\``).join(", ")}.`, ""];
  lines.push("## Summary", "", ...story.map((s) => `- ${s.text}`), "");
  if (bio.found) {
    lines.push("## Health check", "");
    if (findings.length === 0) lines.push("- Nothing looks wrong.");
    for (const f of findings) lines.push(`- **${f.level === "bad" ? "Wrong" : f.level === "warn" ? "Unusual" : "Note"}:** ${f.title}. ${f.detail}`);
    lines.push("");
  }
  const links = bio.links;
  if (links.length) {
    lines.push("## Connected rows", "");
    for (const l of links) lines.push(`- ${l.relation.replace("_", " ")} \`${l.table}\` ${l.key}${l.exists ? "" : " (missing)"}`);
    lines.push("");
  }
  const timed = bio.timeline.filter((e) => e.at);
  if (timed.length) {
    lines.push("## Timeline", "");
    for (const e of timed.slice(0, 30)) lines.push(`- ${day(e.at)}: ${e.label}`);
    lines.push("");
  }
  if (bio.fields.length) {
    lines.push("## Fields (masked)", "", "| Field | Value |", "|---|---|");
    for (const f of bio.fields) lines.push(`| ${f.name} | ${f.masked.replace(/\|/g, "\\|").replace(/\n/g, " ")} |`);
    lines.push("");
  }
  lines.push("_Generated by Strata (read-only). Values are masked._");
  return lines.join("\n");
}
