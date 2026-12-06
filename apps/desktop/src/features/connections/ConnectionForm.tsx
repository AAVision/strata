import { useEffect, useMemo, useState } from "react";
import { Eye, EyeOff, Link2, ListTree, Loader2, Lock, Plug } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input, Label, inputClass } from "@/components/ui/input";
import { api, errorMessage, SSL_MODES, type SessionView, type SslMode, type Target, type UrlPreview } from "@/lib/api";
import { cn } from "@/lib/utils";

type Mode = "url" | "fields";

interface Props {
  onConnected: (s: SessionView) => void;
  onSaved: () => void;
}

/**
 * Connect to any PostgreSQL by URL or by fields. The URL is parsed in Rust;
 * the UI only ever sees a redacted preview. Nothing is stored unless the user
 * saves the connection, and a password is stored only in the OS keychain.
 */
export function ConnectionForm({ onConnected, onSaved }: Props) {
  const [mode, setMode] = useState<Mode>("url");
  const [url, setUrl] = useState("");
  const [showUrl, setShowUrl] = useState(false);
  // Preview result tagged with the URL it was computed for, so stale results are never shown.
  const [checked, setChecked] = useState<{ url: string; preview: UrlPreview | null; error: string | null } | null>(null);

  const [host, setHost] = useState("localhost");
  const [port, setPort] = useState("5432");
  const [dbname, setDbname] = useState("");
  const [user, setUser] = useState("");
  const [sslmode, setSslmode] = useState<SslMode>("prefer");
  const [sslRootCert, setSslRootCert] = useState("");

  const [password, setPassword] = useState("");
  const [save, setSave] = useState(false);
  const [name, setName] = useState("");
  const [remember, setRemember] = useState(true);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Live, debounced preview of the URL (parsed by the Rust backend).
  useEffect(() => {
    const u = url;
    if (mode !== "url" || u.trim() === "") return;
    const t = setTimeout(() => {
      api
        .previewUrl(u)
        .then((p) => setChecked({ url: u, preview: p, error: null }))
        .catch((e) => setChecked({ url: u, preview: null, error: errorMessage(e) }));
    }, 250);
    return () => clearTimeout(t);
  }, [url, mode]);
  const current = checked !== null && checked.url === url && url.trim() !== "" ? checked : null;
  const preview = current?.preview ?? null;
  const previewError = current?.error ?? null;

  const target: Target | null = useMemo(() => {
    if (mode === "url") return url.trim() ? { mode: "url", url: url.trim() } : null;
    const p = Number(port);
    if (!host.trim() || !dbname.trim() || !user.trim() || !Number.isInteger(p) || p < 1 || p > 65535) return null;
    return {
      mode: "fields",
      host: host.trim(),
      port: p,
      dbname: dbname.trim(),
      user: user.trim(),
      sslmode,
      ssl_root_cert: sslRootCert.trim() || null,
    };
  }, [mode, url, host, port, dbname, user, sslmode, sslRootCert]);

  const urlHasPassword = mode === "url" && preview?.has_password === true;
  const canSubmit = target !== null && !busy && (mode === "fields" || preview !== null) && (!save || name.trim() !== "");

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (!target) return;
    setBusy(true);
    setError(null);
    try {
      const pw = urlHasPassword ? null : password || null;
      let session: SessionView;
      if (save) {
        await api.saveConnection({ name: name.trim(), target, password: pw, remember_password: remember });
        onSaved();
        // Without "remember", pass the password (typed, or inside the URL) for this session only.
        session = remember
          ? await api.connectSaved(name.trim())
          : await api.connectSaved(name.trim(), pw, target.mode === "url" ? target.url : null);
      } else {
        session = await api.connectAdhoc(target, pw);
      }
      setPassword("");
      setUrl("");
      onConnected(session);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={submit} className="space-y-4" autoComplete="off">
      <div className="inline-flex rounded-md border border-border bg-muted p-0.5" role="tablist" aria-label="Connection input">
        {(
          [
            ["url", "Database URL", Link2],
            ["fields", "Fields", ListTree],
          ] as const
        ).map(([m, label, Icon]) => (
          <button
            key={m}
            type="button"
            role="tab"
            aria-selected={mode === m}
            onClick={() => setMode(m)}
            className={cn(
              "inline-flex h-7 items-center gap-1.5 rounded px-3 text-xs",
              mode === m ? "bg-card shadow-sm" : "text-muted-foreground hover:text-foreground",
            )}
          >
            <Icon className="size-3.5" />
            {label}
          </button>
        ))}
      </div>

      {mode === "url" ? (
        <div className="space-y-1.5">
          <Label htmlFor="url">PostgreSQL URL</Label>
          <div className="relative">
            <Input
              id="url"
              autoFocus
              spellCheck={false}
              type={showUrl ? "text" : "password"}
              placeholder="postgres://user:password@host:5432/database?sslmode=require"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              className="pr-9 font-mono"
            />
            <button
              type="button"
              onClick={() => setShowUrl((v) => !v)}
              className="absolute right-1.5 top-1.5 rounded p-1 text-muted-foreground hover:bg-muted"
              aria-label={showUrl ? "Hide URL" : "Show URL"}
            >
              {showUrl ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
            </button>
          </div>
          {previewError && <p className="text-xs text-bad">{previewError}</p>}
          {preview && (
            <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-0.5 rounded-md border border-border bg-muted/50 px-3 py-2 font-mono text-xs">
              <dt className="text-muted-foreground">host</dt>
              <dd>
                {preview.host}:{preview.port}
              </dd>
              <dt className="text-muted-foreground">database</dt>
              <dd>{preview.dbname}</dd>
              <dt className="text-muted-foreground">user</dt>
              <dd>{preview.user}</dd>
              <dt className="text-muted-foreground">sslmode</dt>
              <dd>{preview.sslmode}</dd>
              <dt className="text-muted-foreground">password</dt>
              <dd>{preview.has_password ? "in URL (never shown or stored as text)" : "not in URL"}</dd>
            </dl>
          )}
        </div>
      ) : (
        <div className="grid grid-cols-6 gap-3">
          <div className="col-span-4 space-y-1.5">
            <Label htmlFor="host">Host</Label>
            <Input id="host" value={host} onChange={(e) => setHost(e.target.value)} spellCheck={false} />
          </div>
          <div className="col-span-2 space-y-1.5">
            <Label htmlFor="port">Port</Label>
            <Input id="port" inputMode="numeric" value={port} onChange={(e) => setPort(e.target.value)} />
          </div>
          <div className="col-span-3 space-y-1.5">
            <Label htmlFor="db">Database</Label>
            <Input id="db" value={dbname} onChange={(e) => setDbname(e.target.value)} spellCheck={false} />
          </div>
          <div className="col-span-3 space-y-1.5">
            <Label htmlFor="user">User</Label>
            <Input id="user" value={user} onChange={(e) => setUser(e.target.value)} spellCheck={false} />
          </div>
          <div className="col-span-2 space-y-1.5">
            <Label htmlFor="ssl">sslmode</Label>
            <select id="ssl" className={inputClass} value={sslmode} onChange={(e) => setSslmode(e.target.value as SslMode)}>
              {SSL_MODES.map((m) => (
                <option key={m}>{m}</option>
              ))}
            </select>
          </div>
          <div className="col-span-4 space-y-1.5">
            <Label htmlFor="cert">CA certificate path (optional)</Label>
            <Input id="cert" value={sslRootCert} onChange={(e) => setSslRootCert(e.target.value)} placeholder="/path/to/ca.pem" />
          </div>
        </div>
      )}

      {!urlHasPassword && (
        <div className="space-y-1.5">
          <Label htmlFor="pw">Password</Label>
          <Input
            id="pw"
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            placeholder="Leave empty to use PGPASSWORD or ~/.pgpass"
          />
        </div>
      )}

      <div className="space-y-2 rounded-md border border-border p-3">
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} />
          Save this connection
        </label>
        {save && (
          <div className="grid grid-cols-2 items-end gap-3 pl-5">
            <div className="space-y-1.5">
              <Label htmlFor="name">Name</Label>
              <Input id="name" value={name} maxLength={64} onChange={(e) => setName(e.target.value)} placeholder="prod-replica" />
            </div>
            <label className="flex h-8 items-center gap-2">
              <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
              Remember password in the OS keychain
            </label>
          </div>
        )}
      </div>

      {error && <p className="rounded-md border border-bad/40 bg-bad/5 px-3 py-2 text-xs text-bad">{error}</p>}

      <div className="flex items-center justify-between gap-3">
        <p className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
          <Lock className="size-3" />
          Sessions are read-only. URLs are never stored; passwords only in the OS keychain.
        </p>
        <Button type="submit" disabled={!canSubmit}>
          {busy ? <Loader2 className="animate-spin" /> : <Plug />}
          {save ? "Save & connect" : "Connect"}
        </Button>
      </div>
    </form>
  );
}
