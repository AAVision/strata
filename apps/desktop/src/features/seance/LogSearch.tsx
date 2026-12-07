import { useCallback, useEffect, useRef, useState } from "react";
import { Cloud, Loader2, Search, Square } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Label, inputClass } from "@/components/ui/input";
import { GroupPicker } from "@/features/logs/GroupPicker";
import { errorMessage } from "@/lib/api";
import { logsApi, newId, type LogGroupInfo } from "@/lib/logsApi";
import { useCommand } from "@/lib/useCommand";
import { cn } from "@/lib/utils";

const WINDOWS = [
  { label: "24h", ms: 86_400_000 },
  { label: "7d", ms: 7 * 86_400_000 },
  { label: "30d", ms: 30 * 86_400_000 },
];

/**
 * Row → logs: a CloudWatch query filtered server-side to events containing
 * this row's key. The result stays open (so Séance can match it) until the
 * next search or until the panel closes; `onDone` re-summons the row.
 */
export function LogSearch({ rowKey, onDone }: { rowKey: string; onDone: () => void }) {
  const loadSources = useCallback(() => logsApi.sources(), []);
  const sources = useCommand(loadSources);
  const [source, setSource] = useState("");
  const [groups, setGroups] = useState<LogGroupInfo[]>([]);
  const [windowMs, setWindowMs] = useState(WINDOWS[1]?.ms ?? 7 * 86_400_000);
  const [running, setRunning] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const resultRef = useRef<string | null>(null);

  useEffect(
    () => () => {
      if (resultRef.current) void logsApi.release(resultRef.current);
    },
    [],
  );

  const src = source || sources.data?.[0]?.name || "";
  const usableKey = /^[A-Za-z0-9._:@-]{1,128}$/.test(rowKey);

  async function run() {
    if (!src || groups.length === 0 || !usableKey) return;
    const id = newId();
    setRunning(id);
    setError(null);
    setStatus(null);
    try {
      const end = Date.now();
      const q = await logsApi.query({
        query_id: id,
        source: src,
        groups: groups.map((g) => g.name),
        start_ms: end - windowMs,
        end_ms: end,
        // Quoted term: CloudWatch returns only events containing the key.
        pattern: `"${rowKey}"`,
        min_level: null,
        text: null,
        max_events: 5000,
      });
      if (resultRef.current) void logsApi.release(resultRef.current);
      resultRef.current = q.result_id;
      setStatus(
        `${q.total.toLocaleString("en")} CloudWatch event(s) contain “${rowKey}”${q.completeness.kind === "complete" ? "" : " (incomplete: " + q.completeness.kind + ")"}. Matching them to this row…`,
      );
      onDone();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setRunning(null);
    }
  }

  if (sources.loading) return null;
  if ((sources.data ?? []).length === 0) {
    return (
      <p className="text-[11px] text-muted-foreground">
        Add a CloudWatch source under Logs & evidence to search CloudWatch for this row from here.
      </p>
    );
  }
  return (
    <div className="space-y-2 rounded-md border border-dashed border-border p-3">
      <div className="flex items-center gap-2 text-xs font-medium">
        <Cloud className="size-3.5 text-accent" /> Search CloudWatch for <span className="font-mono">{rowKey}</span>
      </div>
      {!usableKey ? (
        <p className="text-[11px] text-warn">This key has characters that can't go into a CloudWatch filter term.</p>
      ) : (
        <>
          <div className="flex flex-wrap items-end gap-3">
            <div className="space-y-1">
              <Label htmlFor="ls-source">Source</Label>
              <select id="ls-source" className={cn(inputClass, "h-7 w-48 text-xs")} value={src} onChange={(e) => { setSource(e.target.value); setGroups([]); }}>
                {sources.data?.map((s) => (
                  <option key={s.name} value={s.name}>
                    {s.name} ({s.region})
                  </option>
                ))}
              </select>
            </div>
            <div className="space-y-1">
              <Label>Last</Label>
              <div className="flex gap-1">
                {WINDOWS.map((w) => (
                  <button
                    key={w.label}
                    type="button"
                    onClick={() => setWindowMs(w.ms)}
                    className={cn("h-7 rounded border px-2 text-xs", windowMs === w.ms ? "border-accent bg-accent/12" : "border-border text-muted-foreground hover:bg-muted")}
                  >
                    {w.label}
                  </button>
                ))}
              </div>
            </div>
            {running ? (
              <Button size="sm" variant="outline" onClick={() => void logsApi.cancel(running)}>
                <Square /> Cancel
              </Button>
            ) : (
              <Button size="sm" onClick={() => void run()} disabled={groups.length === 0}>
                <Search /> Search
              </Button>
            )}
            {running && <Loader2 className="mb-1.5 size-4 animate-spin text-muted-foreground" />}
          </div>
          {src && (
            <div className="max-h-56 overflow-auto rounded border border-border">
              <GroupPicker key={src} source={src} selected={groups} onChange={setGroups} />
            </div>
          )}
          <p className="text-[11px] text-muted-foreground">
            Server-side filter <span className="font-mono">"{rowKey}"</span>, at most 5,000 events; CloudWatch bills the data it scans.
            {/^\d{1,5}$/.test(rowKey) && " Short numeric keys also match unrelated numbers; only events whose ids map to this table are kept."}
          </p>
        </>
      )}
      {status && <p className="text-[11px] text-ok">{status}</p>}
      {error && <p className="text-[11px] text-bad">{error}</p>}
    </div>
  );
}
