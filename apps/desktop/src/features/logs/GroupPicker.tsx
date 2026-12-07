import { useEffect, useState } from "react";
import { Loader2, Search, Star } from "lucide-react";
import { Input } from "@/components/ui/input";
import { errorMessage } from "@/lib/api";
import { logsApi, type LogGroupInfo } from "@/lib/logsApi";
import { cn, formatBytes } from "@/lib/utils";

interface Props {
  source: string;
  selected: LogGroupInfo[];
  onChange: (groups: LogGroupInfo[]) => void;
}

const favKey = (source: string) => `strata.cw.favorites.${source}`;

/** Favourite log groups of a source (names and sizes only), kept on this computer. */
function loadFavs(source: string): LogGroupInfo[] {
  try {
    const v = JSON.parse(localStorage.getItem(favKey(source)) ?? "[]") as unknown;
    return Array.isArray(v) ? (v as LogGroupInfo[]).filter((g) => typeof g?.name === "string") : [];
  } catch {
    return [];
  }
}

/** Searchable list of log groups (server-side substring search); favourites first. */
export function GroupPicker({ source, selected, onChange }: Props) {
  const [pattern, setPattern] = useState("");
  const [favs, setFavsState] = useState<{ source: string; list: LogGroupInfo[] }>(() => ({ source, list: loadFavs(source) }));
  // Re-read when the source changes (derived during render, no effect needed).
  const favList = favs.source === source ? favs.list : loadFavs(source);
  if (favs.source !== source) setFavsState({ source, list: favList });
  const setFavs = (list: LogGroupInfo[]) => {
    setFavsState({ source, list });
    try {
      localStorage.setItem(favKey(source), JSON.stringify(list));
    } catch {
      /* storage unavailable */
    }
  };
  const isFav = (g: LogGroupInfo) => favList.some((f) => f.name === g.name);
  const toggleFav = (g: LogGroupInfo) => setFavs(isFav(g) ? favList.filter((f) => f.name !== g.name) : [...favList, g]);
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
          <span className="flex gap-3">
            {favList.length > 0 && (
              <button
                className="inline-flex items-center gap-1 hover:text-foreground"
                title="Select every favourite log group"
                onClick={() => onChange([...selected.filter((s) => !isFav(s)), ...favList].slice(0, 20))}
              >
                <Star className="size-3 fill-current text-warn" /> select favorites
              </button>
            )}
            {selected.length > 0 && (
              <button className="hover:text-foreground" onClick={() => onChange([])}>
                clear
              </button>
            )}
          </span>
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-auto">
        {loading && (
          <div className="flex items-center gap-2 p-3 text-muted-foreground">
            <Loader2 className="size-3.5 animate-spin" /> Listing log groups…
          </div>
        )}
        {!loading && state?.error && <p className="p-3 text-xs text-bad">{state.error}</p>}
        {!loading && state && !state.error && state.groups.length === 0 && favList.length === 0 && (
          <p className="p-3 text-muted-foreground">No log groups match.</p>
        )}
        {!loading && state && !state.error && (() => {
          const q = pattern.trim().toLowerCase();
          const fresh = new Map(state.groups.map((g) => [g.name, g]));
          const favRows = favList.filter((f) => !q || f.name.toLowerCase().includes(q)).map((f) => fresh.get(f.name) ?? f);
          const rest = state.groups.filter((g) => !isFav(g));
          const row = (g: LogGroupInfo) => (
            <div key={g.name} className={cn("group flex items-start gap-2 px-3 py-1.5 hover:bg-muted", isSel(g) && "bg-accent/10")}>
              <input type="checkbox" className="mt-0.5 cursor-pointer" checked={isSel(g)} onChange={() => toggle(g)} aria-label={`Select ${g.name}`} />
              <button className="min-w-0 flex-1 text-left" onClick={() => toggle(g)}>
                <span className="block truncate font-mono text-xs" title={g.name}>
                  {g.name}
                </span>
                <span className="text-[10px] text-muted-foreground">
                  {g.stored_bytes !== null ? formatBytes(g.stored_bytes) : "size ?"} ·{" "}
                  {g.retention_days ? `${g.retention_days}d retention` : "never expires"}
                  {g.class && g.class !== "STANDARD" ? ` · ${g.class.toLowerCase()}` : ""}
                </span>
              </button>
              <button
                onClick={() => toggleFav(g)}
                title={isFav(g) ? "Remove from favorites" : "Add to favorites (shown first)"}
                aria-label={isFav(g) ? `Unfavorite ${g.name}` : `Favorite ${g.name}`}
                className={cn("mt-0.5 shrink-0", isFav(g) ? "text-warn" : "text-muted-foreground opacity-0 hover:text-foreground group-hover:opacity-100 focus:opacity-100")}
              >
                <Star className={cn("size-3.5", isFav(g) && "fill-current")} />
              </button>
            </div>
          );
          return (
            <>
              {favRows.length > 0 && (
                <>
                  <div className="px-3 pb-0.5 pt-2 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">Favorites</div>
                  {favRows.map(row)}
                  {rest.length > 0 && <div className="px-3 pb-0.5 pt-2 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">All log groups</div>}
                </>
              )}
              {rest.map(row)}
            </>
          );
        })()}
        {!loading && state?.truncated && <p className="p-3 text-[11px] text-warn">Showing the first 1000; refine the search.</p>}
      </div>
    </div>
  );
}
