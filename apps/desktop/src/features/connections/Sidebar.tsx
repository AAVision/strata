import { Cloud, Database, FileText, FlaskConical, KeyRound, Layers, Link2, Network, Plus, Radar, ScrollText, Trash2, X } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { DemoPage } from "@/features/demo/DemoWorkspace";
import type { EvKind } from "@/features/evidence/EvidenceQueryView";
import type { Section } from "@/features/shell/IconRail";
import type { ConnectionView, SessionView } from "@/lib/api";
import type { SourceView as LogSource } from "@/lib/logsApi";
import { cn } from "@/lib/utils";

/** What the Logs area shows: a CloudWatch source (null = add one), or a files/Loki/OTLP query. */
export type LogsView = { kind: "cloudwatch"; name: string | null } | { kind: "evidence"; ev: EvKind };

interface Props {
  section: Exclude<Section, "home">;
  phase: string;
  version: string;
  // Databases
  sessions: SessionView[];
  activeId: string | null;
  connections: ConnectionView[];
  connectingName: string | null;
  onSelectSession: (id: string) => void;
  onCloseSession: (id: string) => void;
  onConnectSaved: (c: ConnectionView) => void;
  onDeleteSaved: (c: ConnectionView) => void;
  onNew: () => void;
  // Logs
  logSources: LogSource[];
  logsView: LogsView;
  onLogsView: (v: LogsView) => void;
  // Demo
  demoPage: DemoPage;
  onDemoPage: (p: DemoPage) => void;
}

function Heading({ children }: { children: React.ReactNode }) {
  return <div className="px-2 pb-1 pt-3 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground first:pt-0">{children}</div>;
}

function NavItem({
  icon: Icon,
  label,
  sub,
  active,
  onClick,
}: {
  icon: LucideIcon;
  label: string;
  sub?: string;
  active?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      onClick={onClick}
      aria-current={active ? "page" : undefined}
      className={cn("flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left", active ? "bg-accent/12 text-foreground" : "hover:bg-muted")}
    >
      <Icon className="size-3.5 shrink-0 text-muted-foreground" />
      <span className="min-w-0 flex-1">
        <span className="block truncate">{label}</span>
        {sub && <span className="block truncate text-[10px] text-muted-foreground">{sub}</span>}
      </span>
    </button>
  );
}

const TITLES: Record<Props["section"], string> = { db: "Databases", logs: "Logs & evidence", demo: "Demo workspace" };

/** The second column: lists for the area chosen in the icon rail. Resizable by its parent. */
export function Sidebar(p: Props) {
  return (
    <div className="flex h-full flex-col bg-card/40">
      <div className="flex h-10 items-center gap-2 border-b border-border px-3">
        <span className="truncate font-semibold tracking-tight">{TITLES[p.section]}</span>
      </div>

      <div className="min-h-0 flex-1 overflow-auto p-2">
        {p.section === "db" && (
          <>
            <Button variant="outline" size="sm" className="mb-2 w-full justify-start" onClick={p.onNew}>
              <Plus /> New connection
            </Button>
            {p.sessions.length > 0 && (
              <>
                <Heading>Open sessions</Heading>
                <ul className="mb-1">
                  {p.sessions.map((s) => (
                    <li key={s.session_id}>
                      <div className={cn("group flex items-center gap-2 rounded-md px-2 py-1.5", s.session_id === p.activeId ? "bg-accent/12" : "hover:bg-muted")}>
                        <span className="size-1.5 shrink-0 rounded-full bg-ok" aria-label="connected" />
                        <button className="min-w-0 flex-1 text-left" onClick={() => p.onSelectSession(s.session_id)}>
                          <span className="block truncate">{s.label}</span>
                          <span className="block truncate font-mono text-[10px] text-muted-foreground">
                            {s.host}/{s.dbname}
                          </span>
                        </button>
                        <button
                          className="rounded p-0.5 text-muted-foreground opacity-0 hover:bg-muted group-hover:opacity-100 focus:opacity-100"
                          onClick={() => p.onCloseSession(s.session_id)}
                          aria-label={`Disconnect ${s.label}`}
                        >
                          <X className="size-3.5" />
                        </button>
                      </div>
                    </li>
                  ))}
                </ul>
              </>
            )}
            <Heading>Saved connections</Heading>
            {p.connections.length === 0 ? (
              <p className="px-2 text-xs text-muted-foreground">None yet. Tick “Save this connection” when connecting.</p>
            ) : (
              <ul>
                {p.connections.map((c) => (
                  <li key={c.name}>
                    <div className="group flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-muted">
                      <Database className="size-3.5 shrink-0 text-muted-foreground" />
                      <button
                        className="min-w-0 flex-1 text-left"
                        onClick={() => p.onConnectSaved(c)}
                        disabled={p.connectingName !== null}
                        title={`${c.user}@${c.host}:${c.port}/${c.dbname}`}
                      >
                        <div className="truncate">{p.connectingName === c.name ? "Connecting…" : c.name}</div>
                        <div className="truncate font-mono text-[10px] text-muted-foreground">
                          {c.host}/{c.dbname}
                        </div>
                      </button>
                      {c.has_saved_password && <KeyRound className="size-3 shrink-0 text-muted-foreground" aria-label="password in keychain" />}
                      <button
                        className="rounded p-0.5 text-muted-foreground opacity-0 hover:text-bad group-hover:opacity-100 focus:opacity-100"
                        onClick={() => p.onDeleteSaved(c)}
                        aria-label={`Delete ${c.name}`}
                      >
                        <Trash2 className="size-3.5" />
                      </button>
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </>
        )}

        {p.section === "logs" && (
          <>
            <Heading>Query</Heading>
            <NavItem
              icon={FileText}
              label="Log files"
              sub="text, JSON lines, .gz"
              active={p.logsView.kind === "evidence" && p.logsView.ev === "files"}
              onClick={() => p.onLogsView({ kind: "evidence", ev: "files" })}
            />
            <NavItem
              icon={Radar}
              label="Grafana Loki"
              sub="LogQL over HTTP, read-only"
              active={p.logsView.kind === "evidence" && p.logsView.ev === "loki"}
              onClick={() => p.onLogsView({ kind: "evidence", ev: "loki" })}
            />
            <NavItem
              icon={ScrollText}
              label="OTLP/JSON files"
              sub="OpenTelemetry logs and traces"
              active={p.logsView.kind === "evidence" && p.logsView.ev === "otlp"}
              onClick={() => p.onLogsView({ kind: "evidence", ev: "otlp" })}
            />
            <Heading>CloudWatch sources</Heading>
            {p.logSources.map((s) => (
              <NavItem
                key={s.name}
                icon={Cloud}
                label={s.name}
                sub={`${s.credentials === "pasted_keys" ? "pasted keys" : (s.profile ?? "default")} · ${s.region}`}
                active={p.logsView.kind === "cloudwatch" && p.logsView.name === s.name}
                onClick={() => p.onLogsView({ kind: "cloudwatch", name: s.name })}
              />
            ))}
            <NavItem
              icon={Plus}
              label="Add CloudWatch source"
              active={p.logsView.kind === "cloudwatch" && p.logsView.name === null}
              onClick={() => p.onLogsView({ kind: "cloudwatch", name: null })}
            />
          </>
        )}

        {p.section === "demo" && (
          <>
            <p className="px-2 pb-2 text-[11px] text-muted-foreground">Synthetic data generated in memory. No database or log source needed.</p>
            <NavItem icon={Network} label="Schema map" sub="fixture tables and foreign keys" active={p.demoPage === "schema"} onClick={() => p.onDemoPage("schema")} />
            <NavItem icon={Layers} label="Dig Site" sub="eras in the fixture data" active={p.demoPage === "digsite"} onClick={() => p.onDemoPage("digsite")} />
            <NavItem icon={Link2} label="Logs → rows" sub="synthetic logs linked to rows" active={p.demoPage === "evidence"} onClick={() => p.onDemoPage("evidence")} />
            <div className="mt-3 flex items-center gap-1.5 px-2 text-[10px] text-muted-foreground">
              <FlaskConical className="size-3" /> seed 42, size xs
            </div>
          </>
        )}
      </div>

      <div className="flex items-center gap-2 border-t border-border px-3 py-2 text-[11px] text-muted-foreground">
        <span>v{p.version}</span>
        <Badge className="ml-auto truncate" title="Roadmap phase of this build">
          phase {p.phase}
        </Badge>
      </div>
    </div>
  );
}
