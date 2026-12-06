import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Input, Label } from "@/components/ui/input";
import { ConnectionForm } from "@/features/connections/ConnectionForm";
import { Sidebar, type Mode } from "@/features/connections/Sidebar";
import { LogsHome } from "@/features/logs/LogsHome";
import { DigSitePanel } from "@/features/digsite/DigSitePanel";
import { SessionView } from "@/features/session/SessionView";
import { api, errorMessage, inDesktopApp, type AppInfo, type ConnectionView, type SessionView as Session } from "@/lib/api";
import { applyTheme, loadTheme, type Theme } from "@/lib/theme";
import { logsApi, type SourceView as LogSource } from "@/lib/logsApi";

export default function App() {
  const desktop = inDesktopApp();
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [connections, setConnections] = useState<ConnectionView[]>([]);
  const [sessions, setSessions] = useState<Session[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [theme, setTheme] = useState<Theme>(loadTheme);
  const [connecting, setConnecting] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [askPassword, setAskPassword] = useState<ConnectionView | null>(null);
  const [password, setPassword] = useState("");
  const [confirmDelete, setConfirmDelete] = useState<ConnectionView | null>(null);
  const [mode, setMode] = useState<Mode>("db");
  const [logSources, setLogSources] = useState<LogSource[]>([]);
  const [activeLog, setActiveLog] = useState<string | null>(null);
  const [demoDig, setDemoDig] = useState(false);

  useEffect(() => applyTheme(theme), [theme]);

  const refresh = useCallback(() => {
    api.listConnections().then(setConnections).catch((e) => setToast(errorMessage(e)));
    logsApi.sources().then(setLogSources).catch((e) => setToast(errorMessage(e)));
  }, []);

  useEffect(() => {
    if (!desktop) return;
    api.appInfo().then(setInfo).catch((e) => setToast(errorMessage(e)));
    refresh();
  }, [desktop, refresh]);

  const addSession = (s: Session) => {
    setSessions((prev) => [...prev, s]);
    setActiveId(s.session_id);
  };

  async function connectSaved(c: ConnectionView, pw: string | null) {
    setConnecting(c.name);
    try {
      addSession(await api.connectSaved(c.name, pw));
    } catch (e) {
      setToast(errorMessage(e));
    } finally {
      setConnecting(null);
    }
  }

  async function closeSession(id: string) {
    await api.disconnect(id).catch(() => undefined);
    setSessions((prev) => {
      const rest = prev.filter((s) => s.session_id !== id);
      setActiveId((cur) => (cur === id ? (rest[rest.length - 1]?.session_id ?? null) : cur));
      return rest;
    });
  }

  if (!desktop) {
    return (
      <div className="flex h-full items-center justify-center p-8">
        <div className="max-w-md rounded-lg border border-border bg-card p-6">
          <div className="mb-2 flex items-center gap-2 font-semibold">
            <AlertTriangle className="size-4 text-warn" /> Not running inside the desktop app
          </div>
          <p className="text-muted-foreground">
            This interface talks to the StrataDB engine through Tauri. Start it with{" "}
            <span className="font-mono">npm run tauri dev</span> from <span className="font-mono">apps/desktop</span>.
          </p>
        </div>
      </div>
    );
  }

  const active = sessions.find((s) => s.session_id === activeId) ?? null;

  return (
    <div className="flex h-full">
      <Sidebar
        mode={mode}
        onMode={setMode}
        logSources={logSources}
        activeLogSource={activeLog}
        onSelectLogSource={setActiveLog}
        phase={info?.phase ?? "…"}
        version={info?.version ?? "…"}
        sessions={sessions}
        activeId={activeId}
        connections={connections}
        connectingName={connecting}
        theme={theme}
        onSelectSession={setActiveId}
        onCloseSession={closeSession}
        onConnectSaved={(c) => {
          if (c.has_saved_password) void connectSaved(c, null);
          else {
            setPassword("");
            setAskPassword(c);
          }
        }}
        onDeleteSaved={setConfirmDelete}
        onNew={() => {
          setActiveId(null);
          setDemoDig(false);
        }}
        onTheme={setTheme}
      />

      <main className="relative min-w-0 flex-1">
        {mode === "logs" ? (
          <LogsHome
            mock={info?.cloudwatch_mock ?? null}
            active={logSources.find((s) => s.name === activeLog) ?? null}
            onSaved={(s) => {
              refresh();
              setLogSources((prev) => [...prev.filter((x) => x.name !== s.name), s]);
              setActiveLog(s.name);
            }}
            onDeleted={() => {
              setActiveLog(null);
              refresh();
            }}
          />
        ) : demoDig && !active ? (
          <div className="flex h-full flex-col">
            <div className="flex items-center gap-2 border-b border-border px-4 py-1.5 text-xs">
              <button className="text-muted-foreground hover:text-foreground" onClick={() => setDemoDig(false)}>
                ← Back
              </button>
            </div>
            <div className="min-h-0 flex-1">
              <DigSitePanel sessionId={null} />
            </div>
          </div>
        ) : active ? (
          <SessionView key={active.session_id} session={active} onDisconnect={() => closeSession(active.session_id)} />
        ) : (
          <div className="h-full overflow-auto">
            <div className="mx-auto max-w-2xl px-6 py-10">
              <h1 className="mb-1 text-lg font-semibold">Connect to a PostgreSQL database</h1>
              <p className="mb-6 text-muted-foreground">
                Paste a connection URL or fill in the fields. StrataDB opens read-only sessions only, and a replica is
                recommended.
              </p>
              <div className="rounded-lg border border-border bg-card p-5">
                <ConnectionForm onConnected={addSession} onSaved={refresh} />
              </div>
              <button
                onClick={() => setDemoDig(true)}
                className="mt-4 w-full rounded-lg border border-dashed border-border p-4 text-left hover:bg-muted/50"
              >
                <div className="font-medium">Try the Dig Site on synthetic data</div>
                <div className="text-muted-foreground">
                  Generates the fixture tables in memory (no database) and runs the era engine on them.
                </div>
              </button>
              {info && <p className="mt-4 font-mono text-[11px] text-muted-foreground">local store: {info.store_path}</p>}
            </div>
          </div>
        )}
      </main>

      <Dialog open={askPassword !== null} onOpenChange={(o) => !o && setAskPassword(null)}>
        <DialogContent>
          <DialogTitle className="mb-1 font-semibold">Password for {askPassword?.name}</DialogTitle>
          <DialogDescription className="mb-4 text-muted-foreground">
            {askPassword?.user}@{askPassword?.host}. Used for this session only; leave empty to use PGPASSWORD or
            ~/.pgpass.
          </DialogDescription>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              const c = askPassword;
              setAskPassword(null);
              if (c) void connectSaved(c, password || null);
              setPassword("");
            }}
            className="space-y-4"
          >
            <div className="space-y-1.5">
              <Label htmlFor="session-pw">Password</Label>
              <Input id="session-pw" type="password" autoFocus value={password} onChange={(e) => setPassword(e.target.value)} />
            </div>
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
            Removes the saved connection and its keychain password from this computer. The database itself is not
            touched.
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
                } catch (e) {
                  setToast(errorMessage(e));
                }
              }}
            >
              Delete
            </Button>
          </div>
        </DialogContent>
      </Dialog>

      {toast && (
        <div role="alert" className="fixed bottom-4 right-4 z-50 flex max-w-md items-start gap-2 rounded-md border border-bad/40 bg-card px-3 py-2 text-xs shadow-lg">
          <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-bad" />
          <span className="flex-1">{toast}</span>
          <button className="text-muted-foreground hover:text-foreground" onClick={() => setToast(null)} aria-label="Dismiss">
            ✕
          </button>
        </div>
      )}
      {connecting && (
        <div className="fixed bottom-4 left-1/2 z-50 flex -translate-x-1/2 items-center gap-2 rounded-md border border-border bg-card px-3 py-1.5 text-xs shadow">
          <Loader2 className="size-3.5 animate-spin" /> Connecting to {connecting}…
        </div>
      )}
    </div>
  );
}
