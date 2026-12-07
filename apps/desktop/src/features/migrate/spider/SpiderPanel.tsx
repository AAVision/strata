import { useCallback, useEffect, useRef, useState } from "react";
import { Check } from "lucide-react";
import { errorMessage } from "@/lib/api";
import { migrateApi, type Location, type MigProgress, type SelfCheck } from "@/lib/migrateApi";
import { spiderApi, type PickColumn, type SpiderOptions, type SpiderProgress, type SpiderReport } from "@/lib/spiderApi";
import { cn } from "@/lib/utils";
import { AnalysisStep, SpiderRunning } from "./AnalysisStep";
import { FixStep } from "./FixStep";
import { PickStep } from "./PickStep";

const STEPS = [
  { n: 1, title: "Pick", sub: "the column everyone should agree with" },
  { n: 2, title: "Spider", sub: "walks every table" },
  { n: 3, title: "Analysis", sub: "where the values live and how they differ" },
  { n: 4, title: "Fix", sub: "checked SQL to make them agree" },
] as const;

/** Any-column migration: pick → spider → analysis → fix. Strata only reads. */
export function SpiderPanel({ sessionId }: { sessionId: string }) {
  const [step, setStep] = useState(1);
  const [columns, setColumns] = useState<PickColumn[] | null>(null);
  const [colErr, setColErr] = useState<string | null>(null);
  const [original, setOriginal] = useState<Location | null>(null);
  const [options, setOptions] = useState<SpiderOptions>({ timeout_secs: 600, include_json: true });
  const [running, setRunning] = useState<string | null>(null);
  const [startedAt, setStartedAt] = useState(0);
  const [progress, setProgress] = useState<SpiderProgress | null>(null);
  const [planProgress, setPlanProgress] = useState<MigProgress | null>(null);
  const [report, setReport] = useState<SpiderReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [check, setCheck] = useState<{ result?: SelfCheck; error?: string; loading?: boolean }>({});
  const runRef = useRef<string | null>(null);

  useEffect(() => {
    let alive = true;
    spiderApi
      .columns(sessionId)
      .then((c) => alive && setColumns(c))
      .catch((e) => alive && setColErr(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [sessionId]);

  useEffect(() => {
    const uns: (() => void)[] = [];
    let alive = true;
    void spiderApi
      .onProgress((p) => {
        if (p.run_id === runRef.current) setProgress(p);
      })
      .then((f) => (alive ? uns.push(f) : f()))
      .catch(() => undefined);
    void migrateApi
      .onProgress((p) => {
        if (p.run_id === runRef.current) setPlanProgress(p);
      })
      .then((f) => (alive ? uns.push(f) : f()))
      .catch(() => undefined);
    return () => {
      alive = false;
      uns.forEach((f) => f());
    };
  }, []);

  const runCheck = useCallback(async () => {
    setCheck({ loading: true });
    try {
      setCheck({ result: await migrateApi.selfcheck(sessionId) });
    } catch (e) {
      setCheck({ error: errorMessage(e) });
    }
  }, [sessionId]);

  async function start() {
    if (!original) return;
    const id = `spider-${Date.now()}`;
    runRef.current = id;
    setRunning(id);
    setStartedAt(Date.now());
    setProgress(null);
    setError(null);
    setStep(2);
    try {
      const r = await spiderApi.run(sessionId, id, original, options);
      setReport(r);
      setStep(3);
    } catch (e) {
      setError(errorMessage(e));
      setStep(1);
    } finally {
      runRef.current = null;
      setRunning(null);
    }
  }

  const canGo = (n: number) => (n === 1 ? !running : n === 2 ? !!running : !!report && !running);

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="border-b border-border px-4 py-3">
        <ol className="flex flex-wrap gap-2">
          {STEPS.map((s) => {
            const state = s.n < step ? "done" : s.n === step ? "now" : "next";
            return (
              <li key={s.n} className="min-w-0 flex-1">
                <button
                  disabled={!canGo(s.n)}
                  onClick={() => setStep(s.n)}
                  className={cn(
                    "flex w-full items-center gap-2 rounded-lg border px-3 py-2 text-left transition-colors disabled:cursor-not-allowed disabled:opacity-50",
                    state === "now" ? "border-accent bg-accent/10" : "border-border hover:bg-muted",
                  )}
                >
                  <span
                    className={cn(
                      "flex size-6 shrink-0 items-center justify-center rounded-full text-[11px] font-semibold",
                      state === "done" ? "bg-ok/15 text-ok" : state === "now" ? "bg-accent text-background" : "bg-muted text-muted-foreground",
                    )}
                  >
                    {state === "done" ? <Check className="size-3.5" /> : s.n}
                  </span>
                  <span className="min-w-0">
                    <span className="block text-xs font-medium">{s.title}</span>
                    <span className="block truncate text-[10px] text-muted-foreground">{s.sub}</span>
                  </span>
                </button>
              </li>
            );
          })}
        </ol>
      </div>
      <div className="min-h-0 flex-1 overflow-auto p-4">
        {error && <div className="mx-auto mb-3 max-w-5xl rounded-md border border-bad/30 bg-bad/5 px-3 py-2 text-xs text-bad">{error}</div>}
        {step === 1 && (
          <PickStep
            columns={columns}
            loading={!columns && !colErr}
            error={colErr}
            original={original}
            onOriginal={setOriginal}
            options={options}
            onOptions={setOptions}
            onStart={() => void start()}
          />
        )}
        {step === 2 && running && <SpiderRunning progress={progress} startedAt={startedAt} onCancel={() => void spiderApi.cancel(running)} />}
        {step === 3 && report && <AnalysisStep sessionId={sessionId} report={report} timeout={options.timeout_secs} onFix={() => setStep(4)} />}
        {step === 4 && report && (
          <FixStep
            sessionId={sessionId}
            report={report}
            timeout={options.timeout_secs}
            check={check}
            runCheck={runCheck}
            progress={planProgress}
            runRef={runRef}
            onBack={() => setStep(3)}
          />
        )}
      </div>
    </div>
  );
}
