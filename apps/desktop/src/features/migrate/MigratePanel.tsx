import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowRight, Check, ClipboardCheck, FileCode2, Search, Target } from "lucide-react";
import { errorMessage } from "@/lib/api";
import { migrateApi, type Action, type Discovery, type Location, type LowerMode, type MigProgress, type Plan, type Profile, type SelfCheck } from "@/lib/migrateApi";
import { locId, proposeTarget } from "@/lib/migrateWords";
import { cn } from "@/lib/utils";
import { FindStep } from "./FindStep";
import { MeasureStep } from "./MeasureStep";
import { PlanStep } from "./PlanStep";
import { TargetStep } from "./TargetStep";

export type ProfileState = { profile?: Profile; error?: string; loading?: boolean };

const STEPS = [
  { n: 1, title: "Find", sub: "every place emails are stored", icon: Search },
  { n: 2, title: "Measure", sub: "how messy each place is", icon: ClipboardCheck },
  { n: 3, title: "Choose", sub: "the one column to keep", icon: Target },
  { n: 4, title: "Plan", sub: "checked SQL to run", icon: FileCode2 },
] as const;

/**
 * Email migration helper: find → measure → choose target → plan. Strata only
 * reads; the result is SQL the user reviews and runs.
 */
export function MigratePanel({ sessionId }: { sessionId: string }) {
  const [step, setStep] = useState(1);
  const [discovery, setDiscovery] = useState<Discovery | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [mode, setMode] = useState<LowerMode>("whole");
  const [profiles, setProfiles] = useState<Record<string, ProfileState>>({});
  const [check, setCheck] = useState<{ result?: SelfCheck; error?: string; loading?: boolean }>({});
  const [target, setTarget] = useState<Location | null>(null);
  const [actions, setActions] = useState<Record<string, Action>>({});
  const [plan, setPlan] = useState<Plan | null>(null);
  const [progress, setProgress] = useState<MigProgress | null>(null);
  const runRef = useRef<string | null>(null);

  useEffect(() => {
    let un: (() => void) | undefined;
    let alive = true;
    migrateApi
      .onProgress((p) => {
        if (p.run_id === runRef.current) setProgress(p);
      })
      .then((f) => (alive ? (un = f) : f()))
      .catch(() => undefined);
    return () => {
      alive = false;
      un?.();
    };
  }, []);

  const chosen = useMemo(() => (discovery?.candidates ?? []).filter((c) => selected.has(locId(c.location))), [discovery, selected]);

  const runCheck = useCallback(async () => {
    setCheck({ loading: true });
    try {
      setCheck({ result: await migrateApi.selfcheck(sessionId) });
    } catch (e) {
      setCheck({ error: errorMessage(e) });
    }
  }, [sessionId]);

  const onDiscovered = (d: Discovery) => {
    setDiscovery(d);
    setSelected(new Set(d.candidates.filter((c) => c.suggested).map((c) => locId(c.location))));
    setProfiles({});
    setPlan(null);
    setTarget(proposeTarget(d.candidates.filter((c) => c.suggested)));
  };

  const changeMode = (m: LowerMode) => {
    setMode(m);
    setProfiles({});
    setPlan(null);
  };

  const canGo = (n: number) => {
    if (n === 1) return true;
    if (n === 2 || n === 3) return chosen.length > 0;
    return plan !== null;
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="border-b border-border px-4 py-3">
        <div className="mb-2.5 flex flex-wrap items-baseline gap-x-3 gap-y-1">
          <h2 className="font-medium">Email migration</h2>
          <p className="text-[11px] text-muted-foreground">
            Find every place an email address is stored, see how messy each one is, and get a checked SQL plan that merges them
            into one column. Strata only reads: you review and run the SQL.
          </p>
        </div>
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
        {step === 1 && (
          <FindStep
            sessionId={sessionId}
            discovery={discovery}
            selected={selected}
            onSelected={setSelected}
            onDiscovered={onDiscovered}
            progress={progress}
            runRef={runRef}
          />
        )}
        {step === 2 && (
          <MeasureStep
            sessionId={sessionId}
            chosen={chosen}
            mode={mode}
            onMode={changeMode}
            profiles={profiles}
            setProfiles={setProfiles}
            check={check}
            runCheck={runCheck}
          />
        )}
        {step === 3 && (
          <TargetStep
            sessionId={sessionId}
            chosen={chosen}
            profiles={profiles}
            target={target}
            onTarget={(t) => {
              setTarget(t);
              setPlan(null);
            }}
            actions={actions}
            setActions={setActions}
            mode={mode}
            progress={progress}
            runRef={runRef}
            onPlan={(p) => {
              setPlan(p);
              setStep(4);
            }}
          />
        )}
        {step === 4 && plan && <PlanStep plan={plan} check={check} runCheck={runCheck} onBack={() => setStep(3)} />}
      </div>

      {step < 3 && (
        <div className="flex items-center justify-end gap-3 border-t border-border px-4 py-2.5">
          <span className="text-[11px] text-muted-foreground">
            {chosen.length} place{chosen.length === 1 ? "" : "s"} selected
          </span>
          <button
            className="inline-flex h-8 items-center gap-1.5 rounded-md bg-primary px-3 text-xs font-medium text-primary-foreground disabled:opacity-50"
            disabled={chosen.length === 0}
            onClick={() => setStep(step + 1)}
          >
            {step === 1 ? "Measure the selected places" : "Choose the column to keep"} <ArrowRight className="size-3.5" />
          </button>
        </div>
      )}
    </div>
  );
}
