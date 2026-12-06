import { Cloud, Database, KeyRound, Monitor, Moon, Plus, Sun, Trash2, X } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { ConnectionView, SessionView } from "@/lib/api";
import type { SourceView as LogSource } from "@/lib/logsApi";
import type { Theme } from "@/lib/theme";
import { cn } from "@/lib/utils";

export type Mode = "db" | "logs";

interface Props {
  mode: Mode;
  onMode: (m: Mode) => void;
  logSources: LogSource[];
  activeLogSource: string | null;
  onSelectLogSource: (name: string | null) => void;
  phase: string;
  version: string;
  sessions: SessionView[];
  activeId: string | null;
  connections: ConnectionView[];
  connectingName: string | null;
  theme: Theme;
  onSelectSession: (id: string) => void;
  onCloseSession: (id: string) => void;
  onConnectSaved: (c: ConnectionView) => void;
  onDeleteSaved: (c: ConnectionView) => void;
  onNew: () => void;
  onTheme: (t: Theme) => void;
}

function StrataMark() {
  // Original mark: a small core sample with three strata.
  return (
    <svg viewBox="0 0 16 22" className="h-5 w-4" aria-hidden>
      <rect x="0.5" y="0.5" width="15" height="21" rx="3" className="fill-card stroke-border" />
      <rect x="2" y="3" width="12" height="4" rx="1" className="fill-accent/90" />
      <rect x="2" y="9" width="12" height="4" rx="1" className="fill-accent/55" />
      <rect x="2" y="15" width="12" height="4" rx="1" className="fill-accent/25" />
    </svg>
  );
}

export function Sidebar(p: Props) {
  const nextTheme: Record<Theme, Theme> = { system: "light", light: "dark", dark: "system" };
  const ThemeIcon = p.theme === "light" ? Sun : p.theme === "dark" ? Moon : Monitor;
  return (
    <nav className="flex w-64 shrink-0 flex-col border-r border-border bg-card/60">
      <div className="flex h-12 items-center gap-2 border-b border-border px-4">
        <StrataMark />
        <span className="font-semibold tracking-tight">StrataDB</span>
        <Badge className="ml-auto" title="Roadmap phase of this build">
          phase {p.phase}
        </Badge>
      </div>

      <div className="flex gap-1 border-b border-border p-2">
        {(
          [
            ["db", "Databases", Database],
            ["logs", "Logs", Cloud],
          ] as const
        ).map(([m, label, Icon]) => (
          <button
            key={m}
            onClick={() => p.onMode(m)}
            className={cn(
              "inline-flex h-7 flex-1 items-center justify-center gap-1.5 rounded-md text-xs",
              p.mode === m ? "bg-accent/15 font-medium text-foreground" : "text-muted-foreground hover:bg-muted",
            )}
          >
            <Icon className="size-3.5" /> {label}
          </button>
        ))}
      </div>

      {p.mode === "logs" ? (
        <div className="min-h-0 flex-1 overflow-auto p-2">
          <Button variant="outline" size="sm" className="mb-3 w-full justify-start" onClick={() => p.onSelectLogSource(null)}>
            <Plus /> Add CloudWatch source
          </Button>
          <div className="px-2 pb-1 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">CloudWatch sources</div>
          {p.logSources.length === 0 ? (
            <p className="px-2 text-xs text-muted-foreground">None yet.</p>
          ) : (
            <ul>
              {p.logSources.map((s) => (
                <li key={s.name}>
                  <button
                    onClick={() => p.onSelectLogSource(s.name)}
                    className={cn(
                      "flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left",
                      p.activeLogSource === s.name ? "bg-accent/12" : "hover:bg-muted",
                    )}
                  >
                    <Cloud className="size-3.5 shrink-0 text-muted-foreground" />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate">{s.name}</span>
                      <span className="block truncate font-mono text-[10px] text-muted-foreground">
                        {s.credentials === "pasted_keys" ? "pasted keys" : (s.profile ?? "default")} · {s.region}
                      </span>
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      ) : (
      <div className="min-h-0 flex-1 overflow-auto p-2">
        <Button variant="outline" size="sm" className="mb-3 w-full justify-start" onClick={p.onNew}>
          <Plus /> New connection
        </Button>

        {p.sessions.length > 0 && (
          <>
            <div className="px-2 pb-1 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">Open sessions</div>
            <ul className="mb-3">
              {p.sessions.map((s) => (
                <li key={s.session_id}>
                  <div
                    className={cn(
                      "group flex items-center gap-2 rounded-md px-2 py-1.5",
                      s.session_id === p.activeId ? "bg-accent/12" : "hover:bg-muted",
                    )}
                  >
                    <span className="size-1.5 shrink-0 rounded-full bg-ok" aria-label="connected" />
                    <button className="min-w-0 flex-1 truncate text-left" onClick={() => p.onSelectSession(s.session_id)}>
                      {s.label}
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

        <div className="px-2 pb-1 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">Saved connections</div>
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
      </div>
      )}

      <div className="flex items-center justify-between border-t border-border px-3 py-2 text-[11px] text-muted-foreground">
        <span>v{p.version}</span>
        <button
          className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 hover:bg-muted hover:text-foreground"
          onClick={() => p.onTheme(nextTheme[p.theme])}
          aria-label={`Theme: ${p.theme}`}
        >
          <ThemeIcon className="size-3.5" /> {p.theme}
        </button>
      </div>
    </nav>
  );
}
