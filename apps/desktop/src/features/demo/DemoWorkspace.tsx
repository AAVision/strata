import { useEffect, useRef, useState } from "react";
import { FlaskConical, Loader2, Play } from "lucide-react";
import { Button } from "@/components/ui/button";
import { EmptyState } from "@/components/ui/page";
import { DigSitePanel } from "@/features/digsite/DigSitePanel";
import { ResultView, type LinkTarget } from "@/features/evidence/ResultView";
import { SchemaPanel } from "@/features/schema/SchemaPanel";
import { errorMessage, type SchemaView } from "@/lib/api";
import { evidenceApi } from "@/lib/evidenceApi";
import { logsApi, newId, type QueryView } from "@/lib/logsApi";

export type DemoPage = "schema" | "digsite" | "evidence";

// Module-level so the loader identity is stable for useCommand.
const loadDemoSchema = (): Promise<SchemaView> => evidenceApi.demoSchema().then((snapshot) => ({ snapshot, claims: [], saved: false }));

const DEMO_TARGETS: LinkTarget[] = [{ label: "synthetic fixture rows (in memory)", run: (id) => evidenceApi.demoCorrelate(id) }];

function DemoLogs() {
  const [q, setQ] = useState<QueryView | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const resultRef = useRef<string | null>(null);

  useEffect(
    () => () => {
      if (resultRef.current) void logsApi.release(resultRef.current);
    },
    [],
  );

  async function generate() {
    setBusy(true);
    setError(null);
    try {
      const r = await evidenceApi.demoLogs(newId());
      if (resultRef.current) void logsApi.release(resultRef.current);
      resultRef.current = r.result_id;
      setQ(r);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  if (q) return <ResultView q={q} sourceLabel="synthetic app.log" targets={DEMO_TARGETS} />;
  return (
    <EmptyState
      icon={FlaskConical}
      title="Synthetic application logs"
      action={
        <Button onClick={() => void generate()} disabled={busy}>
          {busy ? <Loader2 className="animate-spin" /> : <Play />} Generate 20,000 lines
        </Button>
      }
    >
      Writes a temporary <span className="font-mono">app.log</span> that mentions fixture orders and customers (some of which do not
      exist), reads it through the file adapter, then lets you link the ids back to the fixture tables.
      {error && <div className="mt-3 text-bad">{error}</div>}
    </EmptyState>
  );
}

/** Everything the app can show without a database or log source. */
export function DemoWorkspace({ page }: { page: DemoPage }) {
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex items-center gap-2 border-b border-warn/30 bg-warn/8 px-4 py-1.5 text-[11px] text-warn">
        <FlaskConical className="size-3.5" />
        Demo workspace: generated fixture data held in memory. Nothing here comes from or goes to a real database.
      </div>
      <div className="min-h-0 flex-1">
        {page === "schema" && <SchemaPanel load={loadDemoSchema} />}
        {page === "digsite" && <DigSitePanel sessionId={null} />}
        {page === "evidence" && <DemoLogs />}
      </div>
    </div>
  );
}
