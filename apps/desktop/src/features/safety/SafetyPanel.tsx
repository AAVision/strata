import { useCallback } from "react";
import { AlertTriangle, CheckCircle2, Loader2, RefreshCw, ShieldAlert } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ClaimList } from "@/components/ClaimList";
import { api } from "@/lib/api";
import { useCommand } from "@/lib/useCommand";

export function SafetyPanel({ sessionId }: { sessionId: string }) {
  const run = useCallback(() => api.runDoctor(sessionId), [sessionId]);
  const { data: report, error, loading, reload: load } = useCommand(run);

  if (loading && !report) {
    return (
      <div className="flex items-center gap-2 p-6 text-muted-foreground">
        <Loader2 className="size-4 animate-spin" /> Checking safety layers…
      </div>
    );
  }
  if (error) {
    return (
      <div className="m-6 rounded-md border border-bad/40 bg-bad/5 p-4 text-bad">
        <div className="mb-2 font-medium">Safety check failed</div>
        <div className="text-xs">{error}</div>
        <Button variant="outline" size="sm" className="mt-3" onClick={load}>
          Retry
        </Button>
      </div>
    );
  }
  if (!report) return null;

  const allOn = report.layers.every((l) => l.state === "ON");
  return (
    <div className="h-full overflow-auto p-6">
      <div className="mb-5 flex items-start justify-between gap-4">
        <div>
          <div className="flex items-center gap-2 text-base font-semibold">
            {allOn ? <CheckCircle2 className="size-5 text-ok" /> : <ShieldAlert className="size-5 text-warn" />}
            {allOn ? "All five read-only layers are active" : "Some safety layers need attention"}
          </div>
          <div className="mt-1 text-muted-foreground">
            PostgreSQL {report.server_version} · {report.in_recovery ? "hot standby (replica)" : "primary"} · role{" "}
            <span className="font-mono">{report.role}</span> · track_commit_timestamp{" "}
            {report.track_commit_timestamp ? "on" : "off"}
          </div>
        </div>
        <Button variant="outline" size="sm" onClick={load} disabled={loading}>
          <RefreshCw className={loading ? "animate-spin" : ""} /> Re-check
        </Button>
      </div>

      <section className="mb-6 overflow-hidden rounded-lg border border-border bg-card">
        {report.layers.map((l) => (
          <div key={l.layer} className="flex items-start gap-3 border-b border-border px-4 py-2.5 last:border-b-0">
            <Badge tone={l.state === "ON" ? "ok" : l.state === "WARN" ? "warn" : "bad"} className="mt-0.5 w-11 justify-center">
              {l.state}
            </Badge>
            <div className="w-72 shrink-0 font-medium">{l.layer}</div>
            <div className="text-muted-foreground">{l.detail}</div>
          </div>
        ))}
      </section>

      {report.warnings.length > 0 && (
        <section className="mb-6">
          <h3 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Warnings</h3>
          <ul className="space-y-1">
            {report.warnings.map((w) => (
              <li key={w} className="flex items-start gap-2">
                <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-warn" />
                {w}
              </li>
            ))}
          </ul>
        </section>
      )}

      <section>
        <h3 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Claims</h3>
        <ClaimList claims={report.claims} />
      </section>
    </div>
  );
}
