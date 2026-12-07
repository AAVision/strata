import { useEffect, useState } from "react";
import { AlertTriangle, Bell, CheckCircle2, Info, Trash2, X } from "lucide-react";
import { clearNotes, ensureOsPermission, markAllRead, notify, setOsEnabled, useNotes, useOsState, type Note } from "@/lib/notify";
import { cn } from "@/lib/utils";

const ICON = { error: AlertTriangle, success: CheckCircle2, info: Info } as const;
const TONE = { error: "text-bad", success: "text-ok", info: "text-muted-foreground" } as const;
/** Errors stay until dismissed; the rest fade after a few seconds. */
const TTL = { error: 0, success: 4500, info: 4500 } as const;

function time(at: number) {
  return new Date(at).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

function Item({ n, onClose }: { n: Note; onClose?: () => void }) {
  const Icon = ICON[n.kind];
  return (
    <div className="flex items-start gap-2">
      <Icon className={cn("mt-0.5 size-4 shrink-0", TONE[n.kind])} aria-hidden />
      <div className="min-w-0 flex-1">
        <div className="font-medium">{n.title}</div>
        {n.body && <div className="mt-0.5 whitespace-pre-wrap break-words text-muted-foreground">{n.body}</div>}
      </div>
      <span className="shrink-0 font-mono text-[10px] text-muted-foreground">{time(n.at)}</span>
      {onClose && (
        <button className="shrink-0 text-muted-foreground hover:text-foreground" onClick={onClose} aria-label="Dismiss">
          <X className="size-3.5" />
        </button>
      )}
    </div>
  );
}

/** Toasts for new notifications, bottom-right; at most four at a time. */
export function Toaster() {
  const notes = useNotes();
  const [hidden, setHidden] = useState<Set<number>>(() => new Set());
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, []);

  // Ask for OS notification permission at startup, not on the first error.
  useEffect(() => {
    void ensureOsPermission();
  }, []);

  // Uncaught errors anywhere in the UI are notifications too.
  useEffect(() => {
    const onError = (e: ErrorEvent) => notify("error", "Unexpected error", e.message);
    const onRejection = (e: PromiseRejectionEvent) => {
      const r = e.reason as { message?: unknown } | undefined;
      // Backend errors were already announced by the invoke wrapper.
      if (r && typeof r === "object" && "kind" in r) return;
      notify("error", "Unexpected error", String(r?.message ?? e.reason));
    };
    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onRejection);
    return () => {
      window.removeEventListener("error", onError);
      window.removeEventListener("unhandledrejection", onRejection);
    };
  }, []);

  const shown = notes.filter((n) => !hidden.has(n.id) && (TTL[n.kind] === 0 || now - n.at < TTL[n.kind]) && now - n.at < 10 * 60_000).slice(0, 4);
  if (shown.length === 0) return null;
  return (
    <div className="fixed bottom-4 right-4 z-50 flex w-[min(400px,90vw)] flex-col gap-2" aria-live="polite">
      {shown.map((n) => (
        <div
          key={n.id}
          role={n.kind === "error" ? "alert" : "status"}
          className={cn("strata-pop rounded-lg border bg-card px-3 py-2 text-xs shadow-lg", n.kind === "error" ? "border-bad/50" : "border-border")}
        >
          <Item n={n} onClose={() => setHidden((h) => new Set(h).add(n.id))} />
        </div>
      ))}
    </div>
  );
}

/** Bell in the icon rail: unread count and the last 100 notifications. */
export function NotificationBell() {
  const notes = useNotes();
  const os = useOsState();
  const [open, setOpen] = useState(false);
  const unread = notes.filter((n) => !n.read).length;
  const errors = notes.filter((n) => !n.read && n.kind === "error").length;

  return (
    <div className="relative">
      <button
        onClick={() => {
          setOpen((o) => !o);
          markAllRead();
        }}
        title="Notifications"
        aria-label={`Notifications (${unread} unread)`}
        className={cn(
          "relative flex size-9 items-center justify-center rounded-lg transition-colors",
          open ? "bg-accent/15 text-foreground" : "text-muted-foreground hover:bg-muted hover:text-foreground",
        )}
      >
        <Bell className="size-[18px]" />
        {unread > 0 && (
          <span
            className={cn(
              "absolute -right-0.5 -top-0.5 flex h-3.5 min-w-3.5 items-center justify-center rounded-full px-0.5 text-[9px] font-semibold text-white",
              errors > 0 ? "bg-bad" : "bg-accent",
            )}
          >
            {unread > 99 ? "99+" : unread}
          </span>
        )}
      </button>
      {open && (
        <>
          <div className="fixed inset-0 z-40" onClick={() => setOpen(false)} aria-hidden />
          <div className="strata-pop absolute bottom-0 left-11 z-50 flex max-h-[70vh] w-96 flex-col overflow-hidden rounded-lg border border-border bg-card text-xs shadow-2xl">
            <div className="flex items-center gap-2 border-b border-border px-3 py-2">
              <span className="font-semibold">Notifications</span>
              <span className="text-muted-foreground">{notes.length}</span>
              <button className="ml-auto inline-flex items-center gap-1 text-muted-foreground hover:text-foreground" onClick={clearNotes}>
                <Trash2 className="size-3" /> Clear
              </button>
            </div>
            <div className="min-h-0 flex-1 divide-y divide-border overflow-auto">
              {notes.length === 0 ? (
                <p className="p-4 text-center text-muted-foreground">Errors and finished work appear here.</p>
              ) : (
                notes.map((n) => (
                  <div key={n.id} className="px-3 py-2">
                    <Item n={n} />
                  </div>
                ))
              )}
            </div>
            <div className="space-y-1.5 border-t border-border px-3 py-2">
              <div className="flex items-center gap-2">
                <label className="flex items-center gap-2">
                  <input type="checkbox" checked={os.enabled} onChange={(e) => setOsEnabled(e.target.checked)} />
                  Also show as system notifications
                </label>
                <button
                  className="ml-auto rounded border border-border px-2 py-0.5 hover:bg-muted"
                  onClick={() => notify("info", "Test notification", "If you can read this outside Strata, system notifications work.")}
                >
                  Send test
                </button>
              </div>
              {os.enabled && os.permission === "denied" && (
                <p className="text-[10px] text-warn">
                  The system refused permission. On macOS: System Settings → Notifications → Strata (in development builds it may be listed
                  under the terminal app that ran it), allow notifications, then restart Strata.
                </p>
              )}
              {os.enabled && os.permission === "granted" && <p className="text-[10px] text-ok">System notifications allowed.</p>}
            </div>
          </div>
        </>
      )}
    </div>
  );
}
