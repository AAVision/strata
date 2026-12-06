import { useMemo } from "react";
import { Background, BackgroundVariant, Controls, Handle, MarkerType, Position, ReactFlow, type Edge, type Node, type NodeProps } from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import type { CorrelationView } from "@/lib/evidenceApi";
import { cn } from "@/lib/utils";
import { layoutGraph } from "./layout";

type Data = { label: string; sub: string; kind: "source" | "entity" | "table" | "unmapped" };
type CNode = Node<Data, "c">;

function CCard({ data }: NodeProps<CNode>) {
  return (
    <div
      className={cn(
        "w-[190px] rounded-lg border bg-card px-2.5 py-1.5 text-left shadow-sm",
        data.kind === "source" && "border-observed/60",
        data.kind === "entity" && "border-inferred/60 border-dashed",
        data.kind === "table" && "border-border",
        data.kind === "unmapped" && "border-dashed text-muted-foreground",
      )}
    >
      <Handle type="target" position={Position.Left} className="!size-1.5 !border-0 !bg-border" />
      <div className="text-[10px] uppercase tracking-wide text-muted-foreground">{data.kind === "unmapped" ? "no table" : data.kind}</div>
      <div className="truncate font-medium">{data.label}</div>
      <div className="truncate text-[10px] text-muted-foreground">{data.sub}</div>
      <Handle type="source" position={Position.Right} className="!size-1.5 !border-0 !bg-border" />
    </div>
  );
}

const nodeTypes = { c: CCard };

/** Evidence → entity id → table, with link counts on edges (red = absent rows). */
export function CorrelationFlow({ view, sources }: { view: CorrelationView; sources: string[] }) {
  const { nodes, edges } = useMemo(() => {
    const nodes: CNode[] = [];
    const edges: Edge[] = [];
    const perTable = new Map<string, { ok: number; missing: number; weak: number }>();
    for (const l of view.sample) {
      const e = perTable.get(l.table) ?? { ok: 0, missing: 0, weak: 0 };
      if (l.exists) e.ok += 1;
      else e.missing += 1;
      if (l.weak) e.weak += 1;
      perTable.set(l.table, e);
    }
    for (const s of sources) nodes.push({ id: `s:${s}`, type: "c", position: { x: 0, y: 0 }, data: { label: s, sub: `${view.links_total} links in total`, kind: "source" } });
    for (const m of view.mappings) {
      const eid = `e:${m.entity}`;
      const t = perTable.get(m.table) ?? { ok: 0, missing: 0, weak: 0 };
      nodes.push({ id: eid, type: "c", position: { x: 0, y: 0 }, data: { label: `${m.entity}_id`, sub: `mapped by ${m.how} → ${m.column} (${m.data_type})`, kind: "entity" } });
      nodes.push({ id: `t:${m.table}`, type: "c", position: { x: 0, y: 0 }, data: { label: m.table, sub: `${t.ok} existing · ${t.missing} absent (sample)`, kind: "table" } });
      for (const s of sources) {
        edges.push({ id: `${s}-${eid}`, source: `s:${s}`, target: eid, style: { stroke: "var(--observed)" } });
      }
      edges.push({
        id: `${eid}-t`,
        source: eid,
        target: `t:${m.table}`,
        label: t.missing > 0 ? `${t.ok} ✓ · ${t.missing} absent` : `${t.ok} ✓`,
        labelStyle: { fontSize: 10, fill: t.missing > 0 ? "var(--bad)" : "var(--muted-foreground)" },
        labelBgStyle: { fill: "var(--background)" },
        style: { stroke: t.missing > 0 ? "var(--bad)" : "var(--muted-foreground)", strokeDasharray: "5 4", strokeWidth: 1.5 },
        markerEnd: { type: MarkerType.ArrowClosed },
      });
    }
    for (const [name, count] of Object.entries(view.unmapped)) {
      nodes.push({ id: `u:${name}`, type: "c", position: { x: 0, y: 0 }, data: { label: `${name}_id`, sub: `${count} mentions, no matching table`, kind: "unmapped" } });
      for (const s of sources) edges.push({ id: `${s}-u-${name}`, source: `s:${s}`, target: `u:${name}`, style: { stroke: "var(--border)", strokeDasharray: "3 3" } });
    }
    return { nodes: layoutGraph(nodes, edges, { direction: "LR", size: () => ({ w: 190, h: 56 }), rankSep: 120 }), edges };
  }, [view, sources]);

  return (
    <div className="h-[300px] w-full overflow-hidden rounded-md border border-border">
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        fitView
        fitViewOptions={{ padding: 0.2 }}
        nodesConnectable={false}
        proOptions={{ hideAttribution: true }}
      >
        <Background variant={BackgroundVariant.Dots} gap={16} size={1} />
        <Controls showInteractive={false} />
      </ReactFlow>
    </div>
  );
}
