import { useEffect, useState } from "react";
import { Eye, EyeOff, KeyRound } from "lucide-react";
import { Label, inputClass } from "@/components/ui/input";
import { errorMessage } from "@/lib/api";
import { logsApi, type KeysPreview } from "@/lib/logsApi";
import { cn } from "@/lib/utils";

const PLACEHOLDER = `export AWS_ACCESS_KEY_ID="AKIA…"
export AWS_SECRET_ACCESS_KEY="…"
export AWS_SESSION_TOKEN="…"        # only for temporary (ASIA…) keys`;

type Parsed = { text: string; preview: KeysPreview | null; error: string | null };

/**
 * Paste box for `export AWS_…=` lines. The text is parsed in Rust; only a masked summary
 * comes back. The box is masked by default and never spell-checked or autocompleted.
 */
export function KeysInput({
  id,
  text,
  onText,
  remember,
  onRemember,
  onPreview,
}: {
  id: string;
  text: string;
  onText: (t: string) => void;
  remember: boolean;
  onRemember: (r: boolean) => void;
  /** Called with the latest valid preview (or null) so a parent can e.g. take the region hint. */
  onPreview?: (p: KeysPreview | null) => void;
}) {
  const [show, setShow] = useState(false);
  const [parsed, setParsed] = useState<Parsed | null>(null);

  useEffect(() => {
    if (!text.trim()) return;
    let alive = true;
    const t = setTimeout(() => {
      logsApi
        .parseKeys(text)
        .then((preview) => alive && setParsed({ text, preview, error: null }))
        .catch((e) => alive && setParsed({ text, preview: null, error: errorMessage(e) }));
    }, 250);
    return () => {
      alive = false;
      clearTimeout(t);
    };
  }, [text]);

  const current = text.trim() && parsed?.text === text ? parsed : null;
  useEffect(() => {
    onPreview?.(current?.preview ?? null);
  }, [current?.preview, onPreview]);

  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between">
        <Label htmlFor={id}>Access keys</Label>
        <button
          type="button"
          className="inline-flex items-center gap-1 text-[11px] text-muted-foreground hover:text-foreground"
          onClick={() => setShow((s) => !s)}
          aria-pressed={show}
        >
          {show ? <EyeOff className="size-3" /> : <Eye className="size-3" />} {show ? "Hide" : "Show"}
        </button>
      </div>
      <textarea
        id={id}
        value={text}
        onChange={(e) => onText(e.target.value)}
        placeholder={PLACEHOLDER}
        rows={4}
        spellCheck={false}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        data-1p-ignore
        data-lpignore="true"
        className={cn(
          inputClass,
          "h-auto resize-none py-2 font-mono text-[11px] leading-relaxed",
          !show && text && "[-webkit-text-security:disc]",
        )}
      />
      {current?.error && <p className="text-[11px] text-bad">{current.error}</p>}
      {current?.preview && (
        <div className="space-y-1 rounded-md border border-border bg-muted/40 px-3 py-2 text-[11px]">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className="inline-flex items-center gap-1 font-mono">
              <KeyRound className="size-3" /> {current.preview.access_key_id_masked}
            </span>
            <span>{current.preview.temporary ? "temporary (STS)" : "long-lived IAM user key"}</span>
            {current.preview.has_session_token && <span>session token ✓</span>}
            {current.preview.region_hint && <span>region {current.preview.region_hint}</span>}
          </div>
          {current.preview.warnings.map((w) => (
            <p key={w} className="text-muted-foreground">
              {w}
            </p>
          ))}
        </div>
      )}
      <label className="flex items-start gap-2 text-[11px] text-muted-foreground">
        <input type="checkbox" className="mt-0.5" checked={remember} onChange={(e) => onRemember(e.target.checked)} />
        <span>
          Remember in the OS keychain. Unticked, the keys live in memory only and are gone when StrataDB quits. They are
          never written to config files, the local database, or logs.
        </span>
      </label>
    </div>
  );
}
