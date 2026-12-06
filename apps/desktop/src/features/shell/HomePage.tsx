import { ArrowRight, Cloud, Database, FileText, FlaskConical, KeyRound, Layers, Link2, Network, Radar, ScrollText, ShieldCheck } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { Card, Kbd } from "@/components/ui/page";
import type { DemoPage } from "@/features/demo/DemoWorkspace";
import type { LogsView } from "@/features/connections/Sidebar";
import type { ConnectionView } from "@/lib/api";
import type { SourceView as LogSource } from "@/lib/logsApi";
import { StrataMark } from "./IconRail";

function Chip({ icon: Icon, label, onClick }: { icon: LucideIcon; label: string; onClick: () => void }) {
  return (
    <button onClick={onClick} className="inline-flex items-center gap-1.5 rounded-md border border-border bg-background px-2 py-1 text-xs hover:border-accent/60 hover:bg-muted">
      <Icon className="size-3.5 text-muted-foreground" aria-hidden /> {label}
    </button>
  );
}

function StartCard({
  icon: Icon,
  title,
  body,
  cta,
  onClick,
  children,
}: {
  icon: LucideIcon;
  title: string;
  body: string;
  cta: string;
  onClick: () => void;
  children?: React.ReactNode;
}) {
  return (
    <Card className="flex flex-col p-4">
      <div className="mb-2 flex size-9 items-center justify-center rounded-lg bg-accent/12 text-accent">
        <Icon className="size-[18px]" aria-hidden />
      </div>
      <div className="font-medium">{title}</div>
      <p className="mb-3 mt-0.5 flex-1 text-muted-foreground">{body}</p>
      {children && <div className="mb-3 flex flex-wrap gap-1.5">{children}</div>}
      <button onClick={onClick} className="inline-flex items-center gap-1 self-start text-sm font-medium text-accent hover:underline">
        {cta} <ArrowRight className="size-3.5" aria-hidden />
      </button>
    </Card>
  );
}

/** Landing screen: three ways in, plus recent connections and sources. */
export function HomePage({
  connections,
  logSources,
  storePath,
  onNewConnection,
  onConnectSaved,
  onLogs,
  onDemo,
  onPalette,
}: {
  connections: ConnectionView[];
  logSources: LogSource[];
  storePath: string | null;
  onNewConnection: () => void;
  onConnectSaved: (c: ConnectionView) => void;
  onLogs: (v: LogsView) => void;
  onDemo: (p: DemoPage) => void;
  onPalette: () => void;
}) {
  return (
    <div className="h-full overflow-auto">
      <div className="mx-auto max-w-4xl px-6 py-10">
        <div className="mb-8 flex items-center gap-3">
          <StrataMark className="h-8 w-6" />
          <div>
            <h1 className="text-xl font-semibold tracking-tight">What do you want to investigate?</h1>
            <p className="text-muted-foreground">
              Strata reads PostgreSQL read-only and keeps everything on this computer. Press <Kbd>⌘K</Kbd> to jump anywhere.
            </p>
          </div>
        </div>

        <div className="grid gap-3 md:grid-cols-3">
          <StartCard
            icon={Database}
            title="A database"
            body="Connect read-only to see the schema map, the eras in your data (Dig Site) and the story of a single row (Séance)."
            cta="Connect"
            onClick={onNewConnection}
          />
          <StartCard
            icon={ScrollText}
            title="Logs and traces"
            body="Group errors into incidents, find patterns, and check whether the ids in your logs exist as rows."
            cta="Open log files"
            onClick={() => onLogs({ kind: "evidence", ev: "files" })}
          >
            <Chip icon={Cloud} label="CloudWatch" onClick={() => onLogs({ kind: "cloudwatch", name: logSources[0]?.name ?? null })} />
            <Chip icon={Radar} label="Loki" onClick={() => onLogs({ kind: "evidence", ev: "loki" })} />
            <Chip icon={FileText} label="OTLP" onClick={() => onLogs({ kind: "evidence", ev: "otlp" })} />
          </StartCard>
          <StartCard
            icon={FlaskConical}
            title="Just looking"
            body="Explore every view on synthetic data generated in memory. No database, no credentials."
            cta="Open the demo"
            onClick={() => onDemo("digsite")}
          >
            <Chip icon={Network} label="Schema map" onClick={() => onDemo("schema")} />
            <Chip icon={Layers} label="Dig Site" onClick={() => onDemo("digsite")} />
            <Chip icon={Link2} label="Logs → rows" onClick={() => onDemo("evidence")} />
          </StartCard>
        </div>

        {(connections.length > 0 || logSources.length > 0) && (
          <div className="mt-8 grid gap-6 md:grid-cols-2">
            {connections.length > 0 && (
              <section>
                <h2 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Saved connections</h2>
                <Card className="divide-y divide-border">
                  {connections.slice(0, 6).map((c) => (
                    <button key={c.name} onClick={() => onConnectSaved(c)} className="flex w-full items-center gap-2 px-3 py-2 text-left hover:bg-muted/60">
                      <Database className="size-3.5 text-muted-foreground" aria-hidden />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate">{c.name}</span>
                        <span className="block truncate font-mono text-[10px] text-muted-foreground">
                          {c.user}@{c.host}/{c.dbname}
                        </span>
                      </span>
                      {c.has_saved_password && <KeyRound className="size-3 text-muted-foreground" aria-label="password in keychain" />}
                      <ArrowRight className="size-3.5 text-muted-foreground" aria-hidden />
                    </button>
                  ))}
                </Card>
              </section>
            )}
            {logSources.length > 0 && (
              <section>
                <h2 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">CloudWatch sources</h2>
                <Card className="divide-y divide-border">
                  {logSources.slice(0, 6).map((s) => (
                    <button key={s.name} onClick={() => onLogs({ kind: "cloudwatch", name: s.name })} className="flex w-full items-center gap-2 px-3 py-2 text-left hover:bg-muted/60">
                      <Cloud className="size-3.5 text-muted-foreground" aria-hidden />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate">{s.name}</span>
                        <span className="block truncate font-mono text-[10px] text-muted-foreground">{s.region}</span>
                      </span>
                      <ArrowRight className="size-3.5 text-muted-foreground" aria-hidden />
                    </button>
                  ))}
                </Card>
              </section>
            )}
          </div>
        )}

        <div className="mt-8 flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-muted-foreground">
          <span className="inline-flex items-center gap-1">
            <ShieldCheck className="size-3.5 text-ok" aria-hidden /> Read-only sessions · passwords in the OS keychain · no telemetry
          </span>
          <button className="hover:text-foreground" onClick={onPalette}>
            All commands <Kbd>⌘K</Kbd>
          </button>
          {storePath && <span className="font-mono">local store: {storePath}</span>}
        </div>
      </div>
    </div>
  );
}
