import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { AlertTriangle, FileText, Loader2, Play, Radar, ScrollText, Square } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input, Label, inputClass } from "@/components/ui/input";
import { PageHeader, Segmented } from "@/components/ui/page";
import { ResizablePanel } from "@/components/ui/split";
import { errorMessage } from "@/lib/api";
import { evidenceApi, type EvSource } from "@/lib/evidenceApi";
import { logsApi, newId, type Level, type QueryView } from "@/lib/logsApi";
import { fromLocalInput, PRESETS, toLocalInput } from "@/lib/time";
import { cn } from "@/lib/utils";
import { ResultView, type LinkTarget } from "./ResultView";

export type EvKind = "files" | "loki" | "otlp";

interface Form {
  paths: string;
  lokiUrl: string;
  selector: string;
  tenant: string;
  /** Range preset in ms; 0 = all time (files), null = custom. */
  preset: number | null;
  start: string;
  end: string;
  minLevel: Level | "";
  text: string;
  maxEvents: number;
}

const FORM_KEY = "strata.evidence.form";

function loadForm(kind: EvKind): Form {
  const base: Form = {
    paths: "",
    lokiUrl: "http://localhost:3100",
    selector: '{job="app"}',
    tenant: "",
    preset: kind === "loki" ? 3_600_000 : 0,
    start: toLocalInput(Date.now() - 3_600_000),
    end: toLocalInput(Date.now()),
    minLevel: "",
    text: "",
    maxEvents: 10_000,
  };
  try {
    // Saved fields never include the Loki token (memory only).
    const saved = JSON.parse(localStorage.getItem(FORM_KEY) ?? "{}") as Partial<Form>;
    return { ...base, ...saved };
  } catch {
    return base;
  }
}

const KIND_INFO: Record<EvKind, { title: string; help: string }> = {
  files: {
    title: "Log files",
    help: "Plain text or .gz files, or folders of them. JSON lines and common text formats are parsed; timestamps come from each line.",
  },
  otlp: {
    title: "OTLP/JSON files",
    help: "Files written by an OpenTelemetry Collector file exporter (logs and traces, JSON encoding). Protobuf files are not read.",
  },
  loki: {
    title: "Grafana Loki",
    help: "Read-only LogQL queries over HTTP (query_range, labels, index stats). Tokens are kept in memory for this query only.",
  },
};

/** Query log files, Loki or OTLP files, then link the ids in them to a database. */
export function EvidenceQueryView({ kind, onKind, targets }: { kind: EvKind; onKind: (k: EvKind) => void; targets: LinkTarget[] }) {
  const [form, setForm] = useState<Form>(() => loadForm(kind));
  const [token, setToken] = useState("");
  const [running, setRunning] = useState<string | null>(null);
  const [progress, setProgress] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<{ q: QueryView; label: string } | null>(null);
  const resultRef = useRef<string | null>(null);
  const set = <K extends keyof Form>(k: K, v: Form[K]) => setForm((f) => ({ ...f, [k]: v }));

  useEffect(() => {
    try {
      localStorage.setItem(FORM_KEY, JSON.stringify(form));
    } catch {
      /* storage unavailable */
    }
  }, [form]);

  useEffect(() => {
    const un = listen<{ query_id: string; events: number }>("cw-progress", (e) => {
      if (e.payload.query_id === running) setProgress(e.payload.events);
    });
    return () => {
      void un.then((f) => f());
    };
  }, [running]);

  useEffect(
    () => () => {
      if (resultRef.current) void logsApi.release(resultRef.current);
    },
    [],
  );

  // "All time" exists only for files; Loki always gets a bounded range.
  const preset = kind === "loki" && form.preset === 0 ? 3_600_000 : form.preset;

  function range(override?: { start: number; end: number }): { start: number; end: number } | null {
    if (override) return override;
    if (preset === 0) return { start: 0, end: Date.now() + 86_400_000 };
    if (preset !== null) {
      const end = Date.now();
      return { start: end - preset, end };
    }
    const s = fromLocalInput(form.start);
    const e = fromLocalInput(form.end);
    return s !== null && e !== null && e > s ? { start: s, end: e } : null;
  }

  function source(): { src: EvSource; label: string } | string {
    const paths = form.paths
      .split("\n")
      .map((p) => p.trim())
      .filter(Boolean);
    if (kind === "loki") {
      if (!form.lokiUrl.trim()) return "Enter the Loki base URL";
      if (!form.selector.trim()) return "Enter a stream selector such as {job=\"app\"}";
      return {
        src: { kind: "loki", url: form.lokiUrl.trim(), selector: form.selector.trim(), tenant: form.tenant.trim() || null, token: token || null },
        label: `loki ${form.selector.trim()}`,
      };
    }
    if (paths.length === 0) return "Enter at least one file or folder path";
    const label = paths.length === 1 ? (paths[0]?.split(/[\\/]/).pop() ?? "file") : `${paths.length} paths`;
    return { src: { kind, paths }, label };
  }

  async function run(override?: { start: number; end: number }) {
    const r = range(override);
    if (!r) return setError("Invalid time range");
    const s = source();
    if (typeof s === "string") return setError(s);
    if (override) setForm((f) => ({ ...f, preset: null, start: toLocalInput(override.start), end: toLocalInput(override.end) }));
    const id = newId();
    setRunning(id);
    setProgress(0);
    setError(null);
    try {
      const q = await evidenceApi.query({
        query_id: id,
        source: s.src,
        start_ms: r.start,
        end_ms: r.end,
        min_level: form.minLevel || null,
        text: form.text.trim() || null,
        max_events: form.maxEvents,
      });
      if (resultRef.current) void logsApi.release(resultRef.current);
      resultRef.current = q.result_id;
      setResult({ q, label: s.label });
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setRunning(null);
    }
  }

  const presets = kind === "loki" ? PRESETS : [{ label: "all", ms: 0 }, ...PRESETS];
  const info = KIND_INFO[kind];

  return (
    <div className="flex h-full min-h-0">
      <ResizablePanel storageKey="evidence-form" side="left" initial={340} min={280} max={520} className="border-r border-border bg-card/40">
        <form
          className="flex h-full flex-col gap-4 overflow-auto p-4"
          onSubmit={(e) => {
            e.preventDefault();
            if (!running) void run();
          }}
        >
          <PageHeader icon={kind === "loki" ? Radar : kind === "otlp" ? ScrollText : FileText} title={info.title} description={info.help} />
          <Segmented<EvKind>
            value={kind}
            onChange={onKind}
            options={[
              { value: "files", label: "Files" },
              { value: "loki", label: "Loki" },
              { value: "otlp", label: "OTLP JSON" },
            ]}
          />

          {kind === "loki" ? (
            <div className="space-y-3">
              <div className="space-y-1.5">
                <Label htmlFor="loki-url">Base URL</Label>
                <Input id="loki-url" value={form.lokiUrl} onChange={(e) => set("lokiUrl", e.target.value)} placeholder="https://logs.example.com" spellCheck={false} />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="loki-sel">Stream selector</Label>
                <Input id="loki-sel" className="font-mono text-xs" value={form.selector} onChange={(e) => set("selector", e.target.value)} spellCheck={false} />
              </div>
              <div className="grid grid-cols-2 gap-2">
                <div className="space-y-1.5">
                  <Label htmlFor="loki-tenant">Tenant (optional)</Label>
                  <Input id="loki-tenant" value={form.tenant} onChange={(e) => set("tenant", e.target.value)} placeholder="X-Scope-OrgID" />
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor="loki-token">Token (optional)</Label>
                  <Input id="loki-token" type="password" autoComplete="off" value={token} onChange={(e) => setToken(e.target.value)} placeholder="memory only" />
                </div>
              </div>
              <p className="text-[11px] text-muted-foreground">
                Tokens are refused over plain http to non-local hosts, are never saved, and are cleared when you leave this screen.
              </p>
            </div>
          ) : (
            <div className="space-y-1.5">
              <Label htmlFor="ev-paths">Files or folders, one per line</Label>
              <textarea
                id="ev-paths"
                rows={4}
                className={cn(inputClass, "h-auto resize-y py-1.5 font-mono text-xs")}
                value={form.paths}
                onChange={(e) => set("paths", e.target.value)}
                placeholder={kind === "otlp" ? "/var/log/otel/logs.json" : "/var/log/app/app.log\n/var/log/app/"}
                spellCheck={false}
              />
              <p className="text-[11px] text-muted-foreground">Read in place, never modified. Up to 200 paths; lines over 256 KB are cut.</p>
            </div>
          )}

          <div className="space-y-1.5">
            <Label>Time range</Label>
            <div className="flex flex-wrap gap-1">
              {presets.map((p) => (
                <button
                  type="button"
                  key={p.label}
                  onClick={() => set("preset", p.ms)}
                  className={cn("h-6 rounded border px-2 text-xs", preset === p.ms ? "border-accent bg-accent/12" : "border-border text-muted-foreground hover:bg-muted")}
                >
                  {p.label}
                </button>
              ))}
              <button
                type="button"
                onClick={() => set("preset", null)}
                className={cn("h-6 rounded border px-2 text-xs", preset === null ? "border-accent bg-accent/12" : "border-border text-muted-foreground hover:bg-muted")}
              >
                custom
              </button>
            </div>
            {preset === null && (
              <div className="grid gap-1.5">
                <input type="datetime-local" aria-label="Start" className={cn(inputClass, "h-7 text-xs")} value={form.start} onChange={(e) => set("start", e.target.value)} />
                <input type="datetime-local" aria-label="End" className={cn(inputClass, "h-7 text-xs")} value={form.end} onChange={(e) => set("end", e.target.value)} />
              </div>
            )}
          </div>

          <div className="grid grid-cols-2 gap-2">
            <div className="space-y-1.5">
              <Label htmlFor="ev-level">Level</Label>
              <select id="ev-level" className={cn(inputClass, "h-7 text-xs")} value={form.minLevel} onChange={(e) => set("minLevel", e.target.value as Level | "")}>
                <option value="">any</option>
                <option value="warn">warn +</option>
                <option value="error">error +</option>
              </select>
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="ev-max">Max events</Label>
              <select id="ev-max" className={cn(inputClass, "h-7 text-xs")} value={form.maxEvents} onChange={(e) => set("maxEvents", Number(e.target.value))}>
                {[1000, 10_000, 50_000].map((n) => (
                  <option key={n} value={n}>
                    {n.toLocaleString("en")}
                  </option>
                ))}
              </select>
            </div>
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="ev-text">Contains text (optional)</Label>
            <Input id="ev-text" value={form.text} onChange={(e) => set("text", e.target.value)} placeholder="timeout" />
          </div>

          <div className="mt-auto flex gap-2 pt-2">
            {running ? (
              <Button type="button" variant="outline" className="flex-1" onClick={() => void logsApi.cancel(running)}>
                <Square /> Cancel
              </Button>
            ) : (
              <Button type="submit" className="flex-1">
                <Play /> Run query
              </Button>
            )}
          </div>
        </form>
      </ResizablePanel>

      <section className="flex min-w-0 flex-1 flex-col">
        {error && (
          <div role="alert" className="flex items-start gap-2 border-b border-bad/30 bg-bad/5 px-4 py-2 text-xs text-bad">
            <AlertTriangle className="mt-0.5 size-3.5 shrink-0" /> <span className="flex-1">{error}</span>
            <button onClick={() => setError(null)} aria-label="Dismiss">
              ✕
            </button>
          </div>
        )}
        {running && (
          <div className="flex items-center gap-2 border-b border-border px-4 py-2 text-muted-foreground">
            <Loader2 className="size-4 animate-spin" /> Reading events… {progress > 0 && `${progress.toLocaleString("en")} so far`}
          </div>
        )}
        {result ? (
          <div className="min-h-0 flex-1">
            <ResultView key={result.q.result_id} q={result.q} sourceLabel={result.label} targets={targets} onZoom={(s, e) => void run({ start: s, end: e })} />
          </div>
        ) : (
          !running && (
            <div className="flex flex-1 items-center justify-center p-8 text-center text-muted-foreground">
              <div className="max-w-md space-y-2">
                <p>
                  Fill in the source on the left and <b>Run query</b>. Errors are grouped into incidents, other lines into patterns, and ids
                  such as <span className="font-mono">request_id</span> or <span className="font-mono">order_id</span> become pivots.
                </p>
                <p className="text-[11px]">Then open “Database links” to check those ids against an open database session.</p>
              </div>
            </div>
          )
        )}
      </section>
    </div>
  );
}
