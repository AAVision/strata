import { useCallback, useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  Cloud,
  Database,
  FileText,
  FlaskConical,
  Home,
  Layers,
  Link2,
  Loader2,
  Monitor,
  Moon,
  Network,
  PanelLeft,
  Plus,
  Radar,
  ScrollText,
  Sun,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Input, Label } from "@/components/ui/input";
import { PageHeader } from "@/components/ui/page";
import { ResizablePanel } from "@/components/ui/split";
import { ConnectionForm } from "@/features/connections/ConnectionForm";
import { Sidebar, type LogsView } from "@/features/connections/Sidebar";
import { DemoWorkspace, type DemoPage } from "@/features/demo/DemoWorkspace";
import { EvidenceQueryView } from "@/features/evidence/EvidenceQueryView";
import type { LinkTarget } from "@/features/evidence/ResultView";
import { LogsHome } from "@/features/logs/LogsHome";
import { SESSION_TABS, SessionView, type SessionTab } from "@/features/session/SessionView";
import { CommandPalette, type Command } from "@/features/shell/CommandPalette";
import { HomePage } from "@/features/shell/HomePage";
import { Toaster } from "@/features/shell/Notifications";
import { IconRail, type Section } from "@/features/shell/IconRail";
import { api, inDesktopApp, type AppInfo, type ConnectionView, type SessionView as Session } from "@/lib/api";
import { evidenceApi } from "@/lib/evidenceApi";
import { logsApi, type SourceView as LogSource } from "@/lib/logsApi";
import { applyTheme, loadTheme, type Theme } from "@/lib/theme";

function loadSidebarOpen(): boolean {
  try {
    return localStorage.getItem("strata.sidebar") !== "closed";
  } catch {
    return true;
  }
}

export default function App() {
  const desktop = inDesktopApp();
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [connections, setConnections] = useState<ConnectionView[]>([]);
  const [sessions, setSessions] = useState<Session[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [tabs, setTabs] = useState<Record<string, SessionTab>>({});
  const [theme, setTheme] = useState<Theme>(loadTheme);
  const [connecting, setConnecting] = useState<string | null>(null);
  const [askPassword, setAskPassword] = useState<ConnectionView | null>(null);
  const [password, setPassword] = useState("");
  const [rememberPw, setRememberPw] = useState(true);
  const [confirmDelete, setConfirmDelete] = useState<ConnectionView | null>(null);
  const [section, setSection] = useState<Section>("home");
  const [logSources, setLogSources] = useState<LogSource[]>([]);
  const [logsView, setLogsView] = useState<LogsView>({ kind: "evidence", ev: "files" });
  const [demoPage, setDemoPage] = useState<DemoPage>("digsite");
  const [palette, setPalette] = useState(false);
  const [sidebarOpen, setSidebarOpen] = useState(loadSidebarOpen);

  useEffect(() => applyTheme(theme), [theme]);
  useEffect(() => {
    try {
      localStorage.setItem("strata.sidebar", sidebarOpen ? "open" : "closed");
    } catch {
      /* storage unavailable */
    }
  }, [sidebarOpen]);

  const refresh = useCallback(() => {
    api.listConnections().then(setConnections).catch(() => undefined /* notified by the invoke wrapper */);
    logsApi.sources().then(setLogSources).catch(() => undefined /* notified by the invoke wrapper */);
  }, []);

  useEffect(() => {
    if (!desktop) return;
    api.appInfo().then(setInfo).catch(() => undefined /* notified by the invoke wrapper */);
    refresh();
  }, [desktop, refresh]);

  // Global shortcuts: ⌘K palette, ⌘B sidebar.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey) return;
      const k = e.key.toLowerCase();
      if (k === "k") {
        e.preventDefault();
        setPalette((p) => !p);
      } else if (k === "b") {
        e.preventDefault();
        setSidebarOpen((o) => !o);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const addSession = useCallback((s: Session) => {
    setSessions((prev) => [...prev, s]);
    setActiveId(s.session_id);
    setSection("db");
  }, []);

  const connectSaved = useCallback(
    async (c: ConnectionView, pw: string | null, remember = false) => {
      setConnecting(c.name);
      try {
        addSession(await api.connectSaved(c.name, pw, null, remember));
        if (remember && pw) refresh();
      } catch {
        // Already shown as a notification by the invoke wrapper.
      } finally {
        setConnecting(null);
      }
    },
    [addSession, refresh],
  );

  const startConnect = useCallback(
    (c: ConnectionView) => {
      if (c.has_saved_password) void connectSaved(c, null);
      else {
        setPassword("");
        setAskPassword(c);
      }
    },
    [connectSaved],
  );

  const closeSession = useCallback(async (id: string) => {
    await api.disconnect(id).catch(() => undefined);
    setSessions((prev) => {
      const rest = prev.filter((s) => s.session_id !== id);
      setActiveId((cur) => (cur === id ? (rest[rest.length - 1]?.session_id ?? null) : cur));
      return rest;
    });
  }, []);

  const goLogs = useCallback((v: LogsView) => {
    setLogsView(v);
    setSection("logs");
  }, []);
  const goDemo = useCallback((p: DemoPage) => {
    setDemoPage(p);
    setSection("demo");
  }, []);
  const newConnection = useCallback(() => {
    setActiveId(null);
    setSection("db");
  }, []);
  const setTab = useCallback((id: string, t: SessionTab) => setTabs((prev) => ({ ...prev, [id]: t })), []);

  const targets: LinkTarget[] = useMemo(
    () => sessions.map((s) => ({ label: `${s.label} (${s.dbname})`, run: (resultId: string) => evidenceApi.correlate(resultId, s.session_id) })),
    [sessions],
  );

  const active = sessions.find((s) => s.session_id === activeId) ?? null;

  const commands: Command[] = useMemo(() => {
    const c: Command[] = [
      { id: "home", group: "Go to", label: "Home", icon: Home, run: () => setSection("home") },
      { id: "new-conn", group: "Go to", label: "New database connection", icon: Plus, keywords: "connect postgres", run: newConnection },
      { id: "logs-files", group: "Go to", label: "Query log files", icon: FileText, run: () => goLogs({ kind: "evidence", ev: "files" }) },
      { id: "logs-loki", group: "Go to", label: "Query Grafana Loki", icon: Radar, keywords: "logql", run: () => goLogs({ kind: "evidence", ev: "loki" }) },
      { id: "logs-otlp", group: "Go to", label: "Query OTLP/JSON files", icon: ScrollText, keywords: "opentelemetry traces", run: () => goLogs({ kind: "evidence", ev: "otlp" }) },
      { id: "cw-add", group: "Go to", label: "Add CloudWatch source", icon: Cloud, keywords: "aws", run: () => goLogs({ kind: "cloudwatch", name: null }) },
      { id: "demo-schema", group: "Demo", label: "Demo: schema map", icon: Network, run: () => goDemo("schema") },
      { id: "demo-dig", group: "Demo", label: "Demo: Dig Site", icon: Layers, keywords: "eras", run: () => goDemo("digsite") },
      { id: "demo-ev", group: "Demo", label: "Demo: logs linked to rows", icon: Link2, keywords: "correlate", run: () => goDemo("evidence") },
    ];
    if (active) {
      SESSION_TABS.forEach((t, i) =>
        c.push({
          id: `tab-${t.value}`,
          group: active.label,
          label: t.label,
          hint: `⌘${i + 1}`,
          icon: t.icon,
          run: () => {
            setSection("db");
            setTab(active.session_id, t.value);
          },
        }),
      );
    }
    for (const s of sessions)
      c.push({
        id: `sess-${s.session_id}`,
        group: "Open sessions",
        label: `Switch to ${s.label}`,
        hint: `${s.host}/${s.dbname}`,
        icon: Database,
        run: () => {
          setActiveId(s.session_id);
          setSection("db");
        },
      });
    for (const cn of connections)
      c.push({ id: `conn-${cn.name}`, group: "Saved connections", label: `Connect to ${cn.name}`, hint: `${cn.host}/${cn.dbname}`, icon: Database, run: () => startConnect(cn) });
    for (const s of logSources)
      c.push({ id: `cw-${s.name}`, group: "CloudWatch sources", label: `Open ${s.name}`, hint: s.region, icon: Cloud, run: () => goLogs({ kind: "cloudwatch", name: s.name }) });
    c.push(
      { id: "theme-light", group: "Preferences", label: "Theme: light", icon: Sun, run: () => setTheme("light") },
      { id: "theme-dark", group: "Preferences", label: "Theme: dark", icon: Moon, run: () => setTheme("dark") },
      { id: "theme-system", group: "Preferences", label: "Theme: follow system", icon: Monitor, run: () => setTheme("system") },
      { id: "sidebar", group: "Preferences", label: "Toggle sidebar", hint: "⌘B", icon: PanelLeft, run: () => setSidebarOpen((o) => !o) },
    );
    return c;
  }, [active, sessions, connections, logSources, newConnection, goLogs, goDemo, setTab, startConnect]);

  if (!desktop) {
    return (
      <div className="flex h-full items-center justify-center p-8">
        <div className="max-w-md rounded-lg border border-border bg-card p-6">
          <div className="mb-2 flex items-center gap-2 font-semibold">
            <AlertTriangle className="size-4 text-warn" /> Not running inside the desktop app
          </div>
          <p className="text-muted-foreground">
            This interface talks to the Strata engine through Tauri. Start it with <span className="font-mono">npm run tauri dev</span> from{" "}
            <span className="font-mono">apps/desktop</span>.
          </p>
        </div>
      </div>
    );
  }

  const cwActive = logsView.kind === "cloudwatch" ? (logSources.find((s) => s.name === logsView.name) ?? null) : null;

  return (
    <div className="flex h-full">
      <IconRail section={section} onSection={setSection} openSessions={sessions.length} theme={theme} onTheme={setTheme} onPalette={() => setPalette(true)} />

      {section !== "home" && sidebarOpen && (
        <ResizablePanel storageKey="sidebar" side="left" initial={248} min={200} max={420} className="border-r border-border">
          <Sidebar
            section={section}
            phase={info?.phase ?? "…"}
            version={info?.version ?? "…"}
            sessions={sessions}
            activeId={activeId}
            connections={connections}
            connectingName={connecting}
            onSelectSession={setActiveId}
            onCloseSession={(id) => void closeSession(id)}
            onConnectSaved={startConnect}
            onDeleteSaved={setConfirmDelete}
            onNew={newConnection}
            logSources={logSources}
            logsView={logsView}
            onLogsView={setLogsView}
            demoPage={demoPage}
            onDemoPage={setDemoPage}
          />
        </ResizablePanel>
      )}

      <main className="relative min-w-0 flex-1">
        {section === "home" && (
          <HomePage
            connections={connections}
            logSources={logSources}
            storePath={info?.store_path ?? null}
            onNewConnection={newConnection}
            onConnectSaved={startConnect}
            onLogs={goLogs}
            onDemo={goDemo}
            onPalette={() => setPalette(true)}
          />
        )}

        {/* Open sessions and log views stay mounted while hidden, so scans, row
            biographies and log results survive switching areas (Séance's
            "Mentioned in logs" needs the log result to stay open). */}
        {sessions.map((s) => {
          const shown = section === "db" && s.session_id === activeId;
          return (
            <div key={s.session_id} className={shown ? "h-full" : "hidden"}>
              <SessionView
                session={s}
                visible={shown}
                tab={tabs[s.session_id] ?? "safety"}
                onTab={(t) => setTab(s.session_id, t)}
                onDisconnect={() => void closeSession(s.session_id)}
              />
            </div>
          );
        })}

        {section === "db" && !active && (
            <div className="h-full overflow-auto">
              <div className="mx-auto max-w-2xl px-6 py-10">
                <PageHeader
                  icon={Database}
                  title="Connect to a PostgreSQL database"
                  description="Paste a connection URL or fill in the fields. Strata opens read-only sessions only; a replica is recommended."
                  className="mb-6"
                />
                <div className="rounded-lg border border-border bg-card p-5">
                  <ConnectionForm onConnected={addSession} onSaved={refresh} />
                </div>
                <button onClick={() => goDemo("digsite")} className="mt-4 flex w-full items-center gap-3 rounded-lg border border-dashed border-border p-4 text-left hover:bg-muted/50">
                  <FlaskConical className="size-4 text-muted-foreground" />
                  <span>
                    <span className="block font-medium">No database at hand?</span>
                    <span className="block text-muted-foreground">Open the demo workspace: every view on synthetic data held in memory.</span>
                  </span>
                </button>
              </div>
            </div>
        )}

        <div className={section === "logs" && logsView.kind === "evidence" ? "h-full" : "hidden"}>
          <EvidenceQueryView kind={logsView.kind === "evidence" ? logsView.ev : "files"} onKind={(ev) => setLogsView({ kind: "evidence", ev })} targets={targets} />
        </div>
        {logsView.kind === "cloudwatch" && (
          <div className={section === "logs" ? "h-full" : "hidden"}>
            <LogsHome
              mock={info?.cloudwatch_mock ?? null}
              active={cwActive}
              targets={targets}
              onSaved={(s) => {
                refresh();
                setLogSources((prev) => [...prev.filter((x) => x.name !== s.name), s]);
                setLogsView({ kind: "cloudwatch", name: s.name });
              }}
              onDeleted={() => {
                setLogsView({ kind: "cloudwatch", name: null });
                refresh();
              }}
            />
          </div>
        )}

        {section === "demo" && <DemoWorkspace page={demoPage} />}
      </main>

      <CommandPalette open={palette} onClose={() => setPalette(false)} commands={commands} />

      <Dialog open={askPassword !== null} onOpenChange={(o) => !o && setAskPassword(null)}>
        <DialogContent>
          <DialogTitle className="mb-1 font-semibold">Password for {askPassword?.name}</DialogTitle>
          <DialogDescription className="mb-4 text-muted-foreground">
            {askPassword?.user}@{askPassword?.host}. Leave empty to use PGPASSWORD or ~/.pgpass.
          </DialogDescription>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              const c = askPassword;
              setAskPassword(null);
              if (c) void connectSaved(c, password || null, rememberPw);
              setPassword("");
            }}
            className="space-y-4"
          >
            <div className="space-y-1.5">
              <Label htmlFor="session-pw">Password</Label>
              <Input id="session-pw" type="password" autoFocus value={password} onChange={(e) => setPassword(e.target.value)} />
            </div>
            <label className="flex items-start gap-2 text-xs">
              <input type="checkbox" className="mt-0.5" checked={rememberPw} onChange={(e) => setRememberPw(e.target.checked)} />
              <span>
                Remember in the OS keychain (saved only if the connection succeeds), so this connection stops asking. macOS may ask once
                per app launch to let Strata read it.
              </span>
            </label>
            <div className="flex justify-end">
              <Button type="submit">Connect</Button>
            </div>
          </form>
        </DialogContent>
      </Dialog>

      <Dialog open={confirmDelete !== null} onOpenChange={(o) => !o && setConfirmDelete(null)}>
        <DialogContent>
          <DialogTitle className="mb-1 font-semibold">Delete “{confirmDelete?.name}”?</DialogTitle>
          <DialogDescription className="mb-4 text-muted-foreground">
            Removes the saved connection and its keychain password from this computer. The database itself is not touched.
          </DialogDescription>
          <div className="flex justify-end gap-2">
            <Button variant="outline" onClick={() => setConfirmDelete(null)}>
              Cancel
            </Button>
            <Button
              variant="destructive"
              onClick={async () => {
                const c = confirmDelete;
                setConfirmDelete(null);
                if (!c) return;
                try {
                  await api.deleteConnection(c.name);
                  refresh();
                } catch {
                  // Already shown as a notification by the invoke wrapper.
                }
              }}
            >
              Delete
            </Button>
          </div>
        </DialogContent>
      </Dialog>

      <Toaster />
      {connecting && (
        <div className="fixed bottom-4 left-1/2 z-50 flex -translate-x-1/2 items-center gap-2 rounded-md border border-border bg-card px-3 py-1.5 text-xs shadow">
          <Loader2 className="size-3.5 animate-spin" /> Connecting to {connecting}…
        </div>
      )}
    </div>
  );
}
