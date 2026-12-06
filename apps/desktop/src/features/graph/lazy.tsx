// xyflow + dagre load on first use, keeping them out of the startup bundle.
import { Suspense, lazy } from "react";
import { Loader2 } from "lucide-react";

const SchemaMapImpl = lazy(() => import("./SchemaMap").then((m) => ({ default: m.SchemaMap })));
const RowGraphImpl = lazy(() => import("./RowGraph").then((m) => ({ default: m.RowGraph })));
const CorrelationFlowImpl = lazy(() => import("./CorrelationFlow").then((m) => ({ default: m.CorrelationFlow })));

function Loading() {
  return (
    <div className="flex h-full min-h-24 items-center justify-center gap-2 text-muted-foreground">
      <Loader2 className="size-4 animate-spin" /> Loading graph…
    </div>
  );
}

export function SchemaMap(p: React.ComponentProps<typeof SchemaMapImpl>) {
  return (
    <Suspense fallback={<Loading />}>
      <SchemaMapImpl {...p} />
    </Suspense>
  );
}

export function RowGraph(p: React.ComponentProps<typeof RowGraphImpl>) {
  return (
    <Suspense fallback={<Loading />}>
      <RowGraphImpl {...p} />
    </Suspense>
  );
}

export function CorrelationFlow(p: React.ComponentProps<typeof CorrelationFlowImpl>) {
  return (
    <Suspense fallback={<Loading />}>
      <CorrelationFlowImpl {...p} />
    </Suspense>
  );
}
