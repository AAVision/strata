import { useEffect, useState } from "react";
import { Loader2, Search } from "lucide-react";
import { Input } from "@/components/ui/input";
import { errorMessage } from "@/lib/api";
import { logsApi, type LogGroupInfo } from "@/lib/logsApi";
import { cn, formatBytes } from "@/lib/utils";

interface Props {
  source: string;
  selected: LogGroupInfo[];
  onChange: (groups: LogGroupInfo[]) => void;
}

/** Searchable list of log groups (server-side substring search). */
export function GroupPicker({ source, selected, onChange }: Props) {
  const [pattern, setPattern] = useState("");
  const [state, setState] = useState<{ key: string; groups: LogGroupInfo[]; truncated: boolean; error: string | null } | null>(null);
  const key = `${source}|${pattern}`;

  useEffect(() => {
    let alive = true;
    const t = setTimeout(() => {
      logsApi
        .logGroups(source, pattern.trim() || null)
        .then((r) => alive && setState({ key, groups: r.groups, truncated: r.truncated, error: null }))
        .catch((e) => alive && setState({ key, groups: [], truncated: false, error: errorMessage(e) }));
    }, 250);
    return () => {
      alive = false;
      clearTimeout(t);
    };
  }, [source, pattern, key]);

  const loading = state?.key !== key;
  const isSel = (g: LogGroupInfo) => selected.some((s) => s.name === g.name);
  const toggle = (g: LogGroupInfo) =>
    onChange(isSel(g) ? selected.filter((s) => s.name !== g.name) : [...selected, g].slice(0, 20));

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="space-y-2 border-b border-border p-3">
        <div className="relative">
          <Search className="pointer-events-none absolute left-2.5 top-2.5 size-3.5 text-muted-foreground" />
          <Input value={pattern} onChange={(e) => setPattern(e.target.value)} placeholder="Search log groups" className="pl-8" spellCheck={false} />
        </div>
        <div className="flex items-center justify-between text-[11px] text-muted-foreground">
          <span>
            {selected.length} selected{selected.length >= 20 && " (max 20)"}
          </span>
          {selected.length > 0 && (
            <button className="hover:text-foreground" onClick={() => onChange([])}>
              clear
            </button>
          )}
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-auto">
        {loading && (
          <div className="flex items-center gap-2 p-3 text-muted-foreground">
            <Loader2 className="size-3.5 animate-spin" /> Listing log groups…
          </div>
        )}
        {!loading && state?.error && <p className="p-3 text-xs text-bad">{state.error}</p>}
        {!loading && state && !state.error && state.groups.length === 0 && (
          <p className="p-3 text-muted-foreground">No log groups match.</p>
        )}
        {!loading &&
          state?.groups.map((g) => (
            <label
              key={g.name}
              className={cn("flex cursor-pointer items-start gap-2 px-3 py-1.5 hover:bg-muted", isSel(g) && "bg-accent/10")}
            >
              <input type="checkbox" className="mt-0.5" checked={isSel(g)} onChange={() => toggle(g)} />
              <span className="min-w-0 flex-1">
                <span className="block truncate font-mono text-xs" title={g.name}>
                  {g.name}
                </span>
                <span className="text-[10px] text-muted-foreground">
                  {g.stored_bytes !== null ? formatBytes(g.stored_bytes) : "size ?"} ·{" "}
                  {g.retention_days ? `${g.retention_days}d retention` : "never expires"}
                  {g.class && g.class !== "STANDARD" ? ` · ${g.class.toLowerCase()}` : ""}
                </span>
              </span>
            </label>
          ))}
        {!loading && state?.truncated && <p className="p-3 text-[11px] text-warn">Showing the first 1000; refine the search.</p>}
      </div>
    </div>
  );
}
