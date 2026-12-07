import { useMemo, useState } from "react";
import {
  Background,
  BackgroundVariant,
  Controls,
  Handle,
  MarkerType,
  MiniMap,
  Panel,
  Position,
  ReactFlow,
  type Edge,
  type Node,
  type NodeProps,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import { KeyRound, Clock } from "lucide-react";
import type { Table } from "@/lib/api";
import { formatRows } from "@/lib/utils";
import { cn } from "@/lib/utils";
import { layoutGraph } from "./layout";

/** Most tables a map shows at once; bigger schemas show FK-connected tables first. */
export const MAX_MAP_TABLES = 250;

type TableData = { t: Table; selected: boolean; dim: boolean; issues: number; timeCol: string | null; w: number };
type TableNode = Node<TableData, "table">;

/**
 * Card size for a table: wide enough for the whole name on one line (up to
 * MAX_W), and taller when a very long name wraps. Widths are estimates for the
 * 13 px UI font; the name may wrap but is never cut.
 */
const MIN_W = 200;
const MAX_W = 380;
const CHAR_W = 7.6;
export function cardSize(name: string, schema: string): { w: number; h: number } {
  const longest = Math.max(name.length, schema.length * 0.75);
  const w = Math.round(Math.min(MAX_W, Math.max(MIN_W, 24 + longest * CHAR_W)));
  const lines = Math.max(1, Math.ceil((name.length * CHAR_W) / (w - 22)));
  return { w, h: 74 + (lines - 1) * 18 };
}

/** Lets a long snake_case name wrap after its underscores rather than mid-word. */
function breakable(name: string): React.ReactNode {
  const parts = name.split("_");
  return parts.map((p, i) => (
    <span key={i}>
      {p}
      {i < parts.length - 1 && (
        <>
          _<wbr />
        </>
      )}
    </span>
  ));
}

const TIME_NAMES = ["created_at", "created", "inserted_at", "date_created", "creation_date", "created_on"];

function TableCard({ data }: NodeProps<TableNode>) {
  const { t, selected, dim, issues, timeCol, w } = data;
  return (
    <div
      style={{ width: w }}
      title={`${t.schema}.${t.name}`}
      className={cn(
        "rounded-lg border bg-card text-left shadow-sm transition-opacity",
        selected ? "border-accent ring-2 ring-accent/30" : "border-border",
        dim && "opacity-35",
      )}
    >
      <Handle type="target" position={Position.Left} className="!size-2 !border-0 !bg-border" />
      <div className="border-b border-border px-2.5 py-1.5">
        <div className="truncate text-[10px] text-muted-foreground">{t.schema}</div>
        <div className="font-medium leading-snug [overflow-wrap:anywhere]">{breakable(t.name)}</div>
      </div>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 px-2.5 py-1.5 text-[10px] text-muted-foreground">
        <span>{formatRows(t.row_estimate)} rows</span>
        <span>{t.columns.length} cols</span>
        {t.primary_key.length > 0 && (
          <span className="inline-flex items-center gap-0.5" title={`primary key: ${t.primary_key.join(", ")}`}>
            <KeyRound className="size-2.5" />
            {t.primary_key.join(",")}
          </span>
        )}
        {timeCol && (
          <span className="inline-flex items-center gap-0.5 text-observed" title="likely creation-time axis for the Dig Site">
            <Clock className="size-2.5" />
            {timeCol}
          </span>
        )}
        {issues > 0 && <span className="text-bad">{issues} FK issue{issues > 1 ? "s" : ""}</span>}
      </div>
      <Handle type="source" position={Position.Right} className="!size-2 !border-0 !bg-border" />
    </div>
  );
}

const nodeTypes = { table: TableCard };

function key(schema: string, name: string) {
  return `${schema}.${name}`;
}

/**
 * Entity–relationship map from the catalog: one node per table, one edge per
 * foreign key (child → parent). Dashed edge = NOT VALID (orphans possible);
 * red edge = no index starts with the FK columns.
 */
export function SchemaMap({
  tables,
  selected,
  onSelect,
  filter,
}: {
  tables: Table[];
  selected: string | null;
  onSelect: (qualified: string | null) => void;
  filter: string;
}) {
  const [onlyLinked, setOnlyLinked] = useState(false);
  const { nodes, edges, hidden } = useMemo(() => {
    const byKey = new Map(tables.map((t) => [key(t.schema, t.name), t]));
    const linked = new Set<string>();
    for (const t of tables)
      for (const f of t.foreign_keys) {
        if (byKey.has(key(f.ref_schema, f.ref_table))) {
          linked.add(key(t.schema, t.name));
          linked.add(key(f.ref_schema, f.ref_table));
        }
      }
    let shown = tables.filter((t) => !onlyLinked || linked.has(key(t.schema, t.name)));
    let hidden = 0;
    if (shown.length > MAX_MAP_TABLES) {
      shown = [...shown].sort((a, b) => Number(linked.has(key(b.schema, b.name))) - Number(linked.has(key(a.schema, a.name)))).slice(0, MAX_MAP_TABLES);
      hidden = tables.length - shown.length;
    }
    const shownKeys = new Set(shown.map((t) => key(t.schema, t.name)));
    const neighbours = new Set<string>();
    const edges: Edge[] = [];
    for (const t of shown) {
      for (const f of t.foreign_keys) {
        const target = key(f.ref_schema, f.ref_table);
        const source = key(t.schema, t.name);
        if (!shownKeys.has(target)) continue;
        if (selected && (selected === source || selected === target)) {
          neighbours.add(source);
          neighbours.add(target);
        }
        const bad = !f.has_supporting_index;
        edges.push({
          id: `${source}:${f.name}`,
          source,
          target,
          label: f.columns.join(", "),
          labelStyle: { fontSize: 10, fill: "var(--muted-foreground)" },
          labelBgStyle: { fill: "var(--background)" },
          style: { stroke: bad ? "var(--bad)" : "var(--muted-foreground)", strokeWidth: bad ? 1.8 : 1.2, strokeDasharray: f.validated ? undefined : "6 4" },
          markerEnd: { type: MarkerType.ArrowClosed, color: bad ? "var(--bad)" : "var(--muted-foreground)" },
          data: { fk: f },
        });
      }
    }
    const q = filter.trim().toLowerCase();
    const nodes: TableNode[] = shown.map((t) => {
      const k = key(t.schema, t.name);
      const issues = t.foreign_keys.filter((f) => !f.validated || !f.has_supporting_index).length;
      const timeCol = t.columns.find((c) => TIME_NAMES.includes(c.name) && c.data_type.startsWith("timestamp"))?.name ?? null;
      const dim = (q !== "" && !k.toLowerCase().includes(q)) || (selected !== null && neighbours.size > 0 && !neighbours.has(k));
      return { id: k, type: "table", position: { x: 0, y: 0 }, data: { t, selected: selected === k, dim, issues, timeCol, w: cardSize(t.name, t.schema).w } };
    });
    return { nodes: layoutGraph(nodes, edges, { direction: "LR", size: (n) => cardSize(n.data.t.name, n.data.t.schema), rankSep: 110 }), edges, hidden };
  }, [tables, selected, filter, onlyLinked]);

  return (
    <div className="h-full w-full">
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        fitView
        minZoom={0.1}
        maxZoom={2}
        nodesConnectable={false}
        elementsSelectable
        onNodeClick={(_, n) => onSelect(n.id === selected ? null : n.id)}
        onPaneClick={() => onSelect(null)}
        proOptions={{ hideAttribution: true }}
      >
        <Background variant={BackgroundVariant.Dots} gap={18} size={1} />
        <MiniMap pannable zoomable nodeStrokeWidth={2} className="!bg-card" />
        <Controls showInteractive={false} />
        <Panel position="top-left" className="flex items-center gap-3 rounded-md border border-border bg-card/95 px-2.5 py-1.5 text-[11px] text-muted-foreground shadow-sm">
          <span className="inline-flex items-center gap-1">
            <span className="inline-block h-0 w-5 border-t border-muted-foreground" /> foreign key
          </span>
          <span className="inline-flex items-center gap-1">
            <span className="inline-block h-0 w-5 border-t border-dashed border-muted-foreground" /> NOT VALID
          </span>
          <span className="inline-flex items-center gap-1">
            <span className="inline-block h-0 w-5 border-t-2 border-bad" /> no index
          </span>
          <label className="inline-flex items-center gap-1">
            <input type="checkbox" checked={onlyLinked} onChange={(e) => setOnlyLinked(e.target.checked)} /> only linked tables
          </label>
          {hidden > 0 && <span className="text-warn">{hidden} tables not drawn (limit {MAX_MAP_TABLES})</span>}
        </Panel>
      </ReactFlow>
    </div>
  );
}
