// Plain-language summary of a Séance biography: what a person would want to
// know first, in sentences, with the evidence kept in the tabs below.
import type { Biography, Linked, Reliability } from "./seanceApi";

export type Tone = "ok" | "warn" | "bad" | "info";
export type StoryTab = "overview" | "connections" | "logs" | "data" | "details";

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
