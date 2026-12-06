import { useEffect, useMemo, useRef, useState } from "react";
import { CornerDownLeft, Search } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { Kbd } from "@/components/ui/page";
import { cn } from "@/lib/utils";

export interface Command {
  id: string;
  group: string;
  label: string;
  hint?: string;
  icon: LucideIcon;
  /** Extra words that should match (aliases). */
  keywords?: string;
  run: () => void;
}

/** Every query word must appear in label, group, hint or keywords. Label-prefix matches rank first. */
export function filterCommands(commands: Command[], query: string): Command[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return commands;
  const scored: { c: Command; s: number }[] = [];
  for (const c of commands) {
    const hay = `${c.label} ${c.group} ${c.hint ?? ""} ${c.keywords ?? ""}`.toLowerCase();
    if (!words.every((w) => hay.includes(w))) continue;
    const label = c.label.toLowerCase();
    const first = words[0] ?? "";
    const s = label.startsWith(first) ? 0 : label.includes(first) ? 1 : 2;
    scored.push({ c, s });
  }
  return scored.sort((a, b) => a.s - b.s).map((x) => x.c);
}

/** ⌘K: jump anywhere, open a connection or source, run an action. */
export function CommandPalette({ open, onClose, commands }: { open: boolean; onClose: () => void; commands: Command[] }) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const shown = useMemo(() => filterCommands(commands, query), [commands, query]);
  const cur = Math.min(index, Math.max(0, shown.length - 1));

  useEffect(() => {
    if (open) input.current?.focus();
  }, [open]);

  useEffect(() => {
    list.current?.querySelector(`[data-index="${cur}"]`)?.scrollIntoView({ block: "nearest" });
  }, [cur]);

  if (!open) return null;

  const close = () => {
    setQuery("");
    setIndex(0);
    onClose();
  };
  const run = (c: Command | undefined) => {
    if (!c) return;
    close();
    c.run();
  };

  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/30 pt-[12vh]" onMouseDown={close}>
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Command palette"
        className="strata-pop w-[min(640px,92vw)] overflow-hidden rounded-xl border border-border bg-card shadow-2xl"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="flex items-center gap-2 border-b border-border px-3">
          <Search className="size-4 text-muted-foreground" aria-hidden />
          <input
            ref={input}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setIndex(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                close();
              } else if (e.key === "ArrowDown") {
                e.preventDefault();
                setIndex(Math.min(shown.length - 1, cur + 1));
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setIndex(Math.max(0, cur - 1));
              } else if (e.key === "Enter") {
                e.preventDefault();
                run(shown[cur]);
              }
            }}
            placeholder="Search screens, connections, sources and actions…"
            className="h-11 flex-1 bg-transparent text-sm outline-none placeholder:text-muted-foreground/70 focus-visible:outline-none"
            role="combobox"
            aria-expanded="true"
            aria-controls="palette-list"
            aria-activedescendant={shown[cur] ? `cmd-${shown[cur].id}` : undefined}
            spellCheck={false}
          />
          <Kbd>esc</Kbd>
        </div>
        <ul id="palette-list" ref={list} role="listbox" className="max-h-[50vh] overflow-auto p-1.5">
          {shown.length === 0 && <li className="px-3 py-6 text-center text-muted-foreground">No matches.</li>}
          {shown.map((c, i) => {
            const header = query === "" && c.group !== shown[i - 1]?.group ? c.group : null;
            return (
              <li key={c.id} role="presentation">
                {header && <div className="px-2 pb-1 pt-2 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground">{header}</div>}
                <button
                  id={`cmd-${c.id}`}
                  role="option"
                  aria-selected={i === cur}
                  data-index={i}
                  onMouseMove={() => i !== cur && setIndex(i)}
                  onClick={() => run(c)}
                  className={cn("flex w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left", i === cur ? "bg-accent/15" : "")}
                >
                  <c.icon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
                  <span className="min-w-0 flex-1 truncate">{c.label}</span>
                  {c.hint && <span className="shrink-0 truncate text-[11px] text-muted-foreground">{c.hint}</span>}
                  {query !== "" && <span className="shrink-0 text-[10px] text-muted-foreground/70">{c.group}</span>}
                  {i === cur && <CornerDownLeft className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />}
                </button>
              </li>
            );
          })}
        </ul>
        <div className="flex items-center gap-3 border-t border-border px-3 py-1.5 text-[10px] text-muted-foreground">
          <span>
            <Kbd>↑</Kbd> <Kbd>↓</Kbd> move
          </span>
          <span>
            <Kbd>↵</Kbd> open
          </span>
          <span className="ml-auto">
            <Kbd>⌘K</Kbd> toggle
          </span>
        </div>
      </div>
    </div>
  );
}
