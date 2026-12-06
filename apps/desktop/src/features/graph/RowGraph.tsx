import { useMemo } from "react";
import { Background, BackgroundVariant, Controls, Handle, MarkerType, Position, ReactFlow, type Edge, type Node, type NodeProps } from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import { MAX_PER_TABLE } from "@/lib/satellites";
import type { Biography, Linked } from "@/lib/seanceApi";
import { cn } from "@/lib/utils";
import { layoutGraph } from "./layout";

type Data = { title: string; sub: string; kind: "row" | "linked" | "more"; missing?: boolean; inferred?: boolean; mate?: boolean; relation?: string };
type RNode = Node<Data, "row">;

function RowCard({ data }: NodeProps<RNode>) {
  return (
    <div
      className={cn(
        "w-[200px] rounded-lg border px-2.5 py-1.5 text-left shadow-sm",
        data.kind === "row" ? "border-primary bg-primary text-primary-foreground" : "bg-card",
        data.missing && "border-bad text-bad",
        data.mate && "border-accent ring-2 ring-accent/30",
        (data.inferred || data.missing) && "border-dashed",
        data.kind === "more" && "border-dashed text-muted-foreground",
        data.kind === "linked" && !data.missing && !data.mate && "border-border",
      )}
    >
      <Handle type="target" position={Position.Left} className="!size-1.5 !border-0 !bg-border" />
      <div className="truncate text-[10px] opacity-75">{data.relation ?? "this row"}</div>
      <div className="truncate font-medium">{data.title}</div>
      <div className="truncate font-mono text-[10px] opacity-80">{data.sub}</div>
      <Handle type="source" position={Position.Right} className="!size-1.5 !border-0 !bg-border" />
    </div>
  );
}

const nodeTypes = { row: RowCard };

/** Séance graph: parents → this row → children, grouped by table (capped). */
export function RowGraph({ bio }: { bio: Biography }) {
  const { nodes, edges } = useMemo(() => {
    const centre = "row";
    const nodes: RNode[] = [
      {
        id: centre,
        type: "row",
        position: { x: 0, y: 0 },
        data: { title: bio.table, sub: bio.pk.map(([k, v]) => `${k}=${v}`).join(", "), kind: "row" },
      },
    ];
    const edges: Edge[] = [];
    const groups = new Map<string, Linked[]>();
    for (const l of bio.links) {
      const g = `${l.relation}|${l.table}`;
      groups.set(g, [...(groups.get(g) ?? []), l]);
    }
    for (const [g, rows] of groups) {
      const parent = rows[0]?.relation.endsWith("parent") ?? false;
      rows.slice(0, MAX_PER_TABLE).forEach((l, i) => {
        const id = `${g}|${i}`;
        nodes.push({
          id,
          type: "row",
          position: { x: 0, y: 0 },
          data: {
            title: l.table,
            sub: l.exists ? `${l.key}${l.same_xmin ? " · same xmin" : ""}` : `${l.key} · missing`,
            kind: "linked",
            missing: !l.exists,
            inferred: l.status === "INFERRED",
            mate: l.same_xmin,
            relation: `${l.relation.replace("_", " ")} · ${l.via}`,
          },
        });
        const stroke = !l.exists ? "var(--bad)" : l.same_xmin ? "var(--accent)" : "var(--muted-foreground)";
        edges.push({
          id: `e-${id}`,
          source: parent ? id : centre,
          target: parent ? centre : id,
          style: { stroke, strokeDasharray: l.status === "INFERRED" || !l.exists ? "5 4" : undefined, strokeWidth: l.same_xmin ? 2.2 : 1.3 },
          markerEnd: { type: MarkerType.ArrowClosed, color: stroke },
        });
      });
      if (rows.length > MAX_PER_TABLE) {
        const id = `${g}|more`;
        nodes.push({ id, type: "row", position: { x: 0, y: 0 }, data: { title: rows[0]?.table ?? "", sub: `+${rows.length - MAX_PER_TABLE} more rows`, kind: "more", relation: rows[0]?.relation } });
        edges.push({ id: `e-${id}`, source: parent ? id : centre, target: parent ? centre : id, style: { stroke: "var(--border)", strokeDasharray: "3 3" } });
      }
    }
    return { nodes: layoutGraph(nodes, edges, { direction: "LR", size: () => ({ w: 200, h: 58 }), nodeSep: 14, rankSep: 90 }), edges };
  }, [bio]);

  return (
    <div className="h-[360px] w-full overflow-hidden rounded-md border border-border">
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        fitView
        fitViewOptions={{ padding: 0.15 }}
        nodesConnectable={false}
        proOptions={{ hideAttribution: true }}
      >
        <Background variant={BackgroundVariant.Dots} gap={16} size={1} />
        <Controls showInteractive={false} />
      </ReactFlow>
    </div>
  );
}
