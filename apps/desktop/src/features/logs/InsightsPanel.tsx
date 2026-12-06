import { useEffect, useMemo, useState } from "react";
import { AlertTriangle, DollarSign, Loader2, Play, Square } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input, Label, inputClass } from "@/components/ui/input";
import { errorMessage } from "@/lib/api";
import { logsApi, newId, type CostEstimate, type InsightsResult, type LogGroupInfo } from "@/lib/logsApi";
import { formatUsd } from "@/lib/time";
import { cn, formatBytes } from "@/lib/utils";

interface Props {
  source: string;
  groups: LogGroupInfo[];
  startMs: number;
  endMs: number;
}

const MAX_RENDER = 1000;

/** Logs Insights: billed per GB scanned, so an estimate is shown and the user confirms before running. */
export function InsightsPanel({ source, groups, startMs, endMs }: Props) {
  const [templates, setTemplates] = useState<Array<{ name: string; query: string }>>([]);
  const [query, setQuery] = useState("fields @timestamp, @logStream, @message\n| sort @timestamp desc\n| limit 100");
  const [price, setPrice] = useState("0.005");
  const [estimate, setEstimate] = useState<CostEstimate | null>(null);
  const [confirmed, setConfirmed] = useState(false);
  const [running, setRunning] = useState<string | null>(null);
  const [result, setResult] = useState<InsightsResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const usdPerGb = Number(price) > 0 ? Number(price) : 0.005;
  const estimateKey = useMemo(() => `${groups.map((g) => g.name).join(",")}|${startMs}|${endMs}|${usdPerGb}`, [groups, startMs, endMs, usdPerGb]);

  useEffect(() => {
    logsApi.templates().then(setTemplates).catch(() => undefined);
  }, []);

  useEffect(() => {
    if (groups.length === 0) return;
    let alive = true;
    logsApi
      .estimate(groups, startMs, endMs, usdPerGb)
      .then((e) => alive && setEstimate(e))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [estimateKey]);

  async function run() {
    const id = newId();
    setRunning(id);
    setError(null);
    setResult(null);
    try {
      setResult(
        await logsApi.insights({
          query_id: id,
          source,
          groups: groups.map((g) => g.name),
          start_ms: startMs,
          end_ms: endMs,
          query: query.replace("REQUEST_ID", ""),
          limit: 1000,
          usd_per_gb: usdPerGb,
        }),
      );
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setRunning(null);
      setConfirmed(false);
    }
  }

  if (groups.length === 0) return <p className="p-8 text-center text-muted-foreground">Select one or more log groups first.</p>;

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="space-y-3 border-b border-border p-4">
        <div className="flex flex-wrap items-end gap-3">
          <div className="space-y-1.5">
            <Label htmlFor="tpl">Template</Label>
            <select id="tpl" className={cn(inputClass, "w-64")} value="" onChange={(e) => e.target.value && setQuery(e.target.value)}>
              <option value="">Choose a template…</option>
              {templates.map((t) => (
                <option key={t.name} value={t.query}>
                  {t.name}
                </option>
              ))}
            </select>
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="price">USD per GB scanned</Label>
            <Input id="price" className="w-28" value={price} onChange={(e) => setPrice(e.target.value)} inputMode="decimal" />
          </div>
        </div>
        <textarea
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          rows={5}
          spellCheck={false}
          className="w-full rounded-md border border-border bg-card p-2 font-mono text-xs"
          aria-label="Logs Insights query"
        />
        {estimate && (
          <div className="flex items-start gap-2 rounded-md border border-warn/40 bg-warn/5 p-2 text-xs">
            <DollarSign className="mt-0.5 size-3.5 shrink-0 text-warn" />
            <div>
              <div className="font-medium">
                Estimated cost: {formatUsd(estimate.usd_low)} – {formatUsd(estimate.usd_high)}
                {estimate.bytes !== null && <span className="text-muted-foreground"> (up to ~{formatBytes(estimate.bytes)} scanned)</span>}
              </div>
              <div className="text-muted-foreground">{estimate.note}</div>
            </div>
          </div>
        )}
        <div className="flex items-center justify-between gap-3">
          <label className="flex items-center gap-2 text-xs">
            <input type="checkbox" checked={confirmed} onChange={(e) => setConfirmed(e.target.checked)} />
            I understand Logs Insights is billed per GB scanned
          </label>
          {running ? (
            <Button variant="outline" onClick={() => logsApi.cancel(running)}>
              <Square /> Stop query
            </Button>
          ) : (
            <Button onClick={run} disabled={!confirmed || !query.trim()}>
              <Play /> Run Insights query
            </Button>
          )}
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-auto">
        {running && (
          <div className="flex items-center gap-2 p-4 text-muted-foreground">
            <Loader2 className="size-4 animate-spin" /> Query running in CloudWatch…
          </div>
        )}
        {error && (
          <p className="m-4 flex items-start gap-2 rounded-md border border-bad/40 bg-bad/5 p-3 text-xs text-bad">
            <AlertTriangle className="size-3.5" /> {error}
          </p>
        )}
        {result && (
          <>
            <div className="flex flex-wrap gap-x-4 border-b border-border px-4 py-2 text-xs text-muted-foreground">
              <span>status {result.status}</span>
              <span>{result.rows.length.toLocaleString("en")} rows</span>
              <span>{Math.round(result.stats.records_scanned).toLocaleString("en")} records scanned</span>
              <span>{formatBytes(result.stats.bytes_scanned)} scanned</span>
              <span className="font-medium text-foreground">actual cost ≈ {formatUsd(result.stats.usd_actual)}</span>
            </div>
            <table className="w-full font-mono text-[11px]">
              <thead className="sticky top-0 bg-muted text-left">
                <tr>
                  {result.columns.map((c) => (
                    <th key={c} className="px-3 py-1 font-medium">
                      {c}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {result.rows.slice(0, MAX_RENDER).map((r, i) => (
                  <tr key={i} className="border-t border-border align-top">
                    {result.columns.map((c) => (
                      <td key={c} className="max-w-xl whitespace-pre-wrap break-words px-3 py-1">
                        {r[c] ?? ""}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
            {result.rows.length > MAX_RENDER && <p className="p-3 text-[11px] text-muted-foreground">Showing the first {MAX_RENDER} rows.</p>}
          </>
        )}
      </div>
    </div>
  );
}
