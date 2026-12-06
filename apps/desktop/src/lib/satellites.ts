// Pure layout for the Séance satellite graph: the row in the centre, parents
// on the left, children on the right, grouped by table, capped per group.
import type { Linked } from "./seanceApi";

export interface SatNode {
  id: string;
  x: number;
  y: number;
  label: string;
  sub: string;
  side: "left" | "right";
  missing: boolean;
  inferred: boolean;
  mate: boolean;
  /** Collapsed node standing for `hidden` more rows of the same table. */
  hidden: number;
}

export interface SatLayout {
  width: number;
  height: number;
  centre: { x: number; y: number };
  nodes: SatNode[];
}

export const MAX_PER_TABLE = 4;

export function satellites(links: Linked[], width = 760): SatLayout {
  const left = links.filter((l) => l.relation.endsWith("parent"));
  const right = links.filter((l) => l.relation.endsWith("child"));
  const group = (ls: Linked[]) => {
    const by = new Map<string, Linked[]>();
    for (const l of ls) by.set(l.table, [...(by.get(l.table) ?? []), l]);
    return [...by.entries()];
  };
  const place = (ls: Linked[], side: "left" | "right"): Omit<SatNode, "y">[] => {
    const out: Omit<SatNode, "y">[] = [];
    for (const [table, rows] of group(ls)) {
      rows.slice(0, MAX_PER_TABLE).forEach((l, i) =>
        out.push({
          id: `${side}:${table}:${l.key}:${i}`,
          x: side === "left" ? 110 : width - 110,
          label: table,
          sub: l.exists ? l.key : `${l.key} (missing)`,
          side,
          missing: !l.exists,
          inferred: l.status === "INFERRED",
          mate: l.same_xmin,
          hidden: 0,
        }),
      );
      if (rows.length > MAX_PER_TABLE) {
        out.push({
          id: `${side}:${table}:more`,
          x: side === "left" ? 110 : width - 110,
          label: table,
          sub: `+${rows.length - MAX_PER_TABLE} more`,
          side,
          missing: false,
          inferred: rows[0]?.status === "INFERRED",
          mate: false,
          hidden: rows.length - MAX_PER_TABLE,
        });
      }
    }
    return out;
  };
  const l = place(left, "left");
  const r = place(right, "right");
  const rows = Math.max(l.length, r.length, 1);
  const step = 54;
  const height = Math.max(160, rows * step + 40);
  const ys = (n: number) => Array.from({ length: n }, (_, i) => height / 2 + (i - (n - 1) / 2) * step);
  const ly = ys(l.length);
  const ry = ys(r.length);
  return {
    width,
    height,
    centre: { x: width / 2, y: height / 2 },
    nodes: [...l.map((n, i) => ({ ...n, y: ly[i] ?? 0 })), ...r.map((n, i) => ({ ...n, y: ry[i] ?? 0 }))],
  };
}
