// dagre layout for xyflow graphs: returns positioned nodes (top-left origin).
import dagre from "@dagrejs/dagre";
import type { Edge, Node } from "@xyflow/react";

export function layoutGraph<N extends Node>(
  nodes: N[],
  edges: Edge[],
  opts: { direction?: "LR" | "TB" | "RL"; nodeSep?: number; rankSep?: number; size?: (n: N) => { w: number; h: number } } = {},
): N[] {
  const g = new dagre.graphlib.Graph();
  g.setGraph({ rankdir: opts.direction ?? "LR", nodesep: opts.nodeSep ?? 30, ranksep: opts.rankSep ?? 80, marginx: 20, marginy: 20 });
  g.setDefaultEdgeLabel(() => ({}));
  const sizes = new Map<string, { w: number; h: number }>();
  for (const n of nodes) {
    const s = opts.size?.(n) ?? { w: n.measured?.width ?? 180, h: n.measured?.height ?? 60 };
    sizes.set(n.id, s);
    g.setNode(n.id, { width: s.w, height: s.h });
  }
  for (const e of edges) {
    if (sizes.has(e.source) && sizes.has(e.target)) g.setEdge(e.source, e.target);
  }
  dagre.layout(g);
  return nodes.map((n) => {
    const p = g.node(n.id);
    const s = sizes.get(n.id) ?? { w: 180, h: 60 };
    return { ...n, position: { x: (p?.x ?? 0) - s.w / 2, y: (p?.y ?? 0) - s.h / 2 } };
  });
}
