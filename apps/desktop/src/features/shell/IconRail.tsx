import { Database, FlaskConical, Home, Monitor, Moon, ScrollText, Search, Sun } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import type { Theme } from "@/lib/theme";
import { NotificationBell } from "./Notifications";
import { cn } from "@/lib/utils";

export type Section = "home" | "db" | "logs" | "demo";

export function StrataMark({ className }: { className?: string }) {
  // Original mark: a small core sample with three strata.
  return (
    <svg viewBox="0 0 16 22" className={cn("h-5 w-4", className)} aria-hidden>
      <rect x="0.5" y="0.5" width="15" height="21" rx="3" className="fill-card stroke-border" />
      <rect x="2" y="3" width="12" height="4" rx="1" className="fill-accent/90" />
      <rect x="2" y="9" width="12" height="4" rx="1" className="fill-accent/55" />
      <rect x="2" y="15" width="12" height="4" rx="1" className="fill-accent/25" />
    </svg>
  );
}

const ITEMS: { section: Section; label: string; icon: LucideIcon }[] = [
  { section: "home", label: "Home", icon: Home },
  { section: "db", label: "Databases", icon: Database },
  { section: "logs", label: "Logs & evidence", icon: ScrollText },
  { section: "demo", label: "Demo workspace", icon: FlaskConical },
];

function RailButton({
  label,
  icon: Icon,
  active,
  badge,
  onClick,
}: {
  label: string;
  icon: LucideIcon;
  active?: boolean;
  badge?: number;
  onClick: () => void;
}) {
  return (
    <button
      onClick={onClick}
      title={label}
      aria-label={label}
      aria-current={active ? "page" : undefined}
      className={cn(
        "relative flex size-9 items-center justify-center rounded-lg transition-colors",
        active ? "bg-accent/15 text-foreground" : "text-muted-foreground hover:bg-muted hover:text-foreground",
      )}
    >
      {active && <span className="absolute -left-2 h-5 w-0.5 rounded-full bg-accent" aria-hidden />}
      <Icon className="size-[18px]" />
      {badge !== undefined && badge > 0 && (
        <span className="absolute -right-0.5 -top-0.5 flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-ok px-0.5 text-[9px] font-semibold text-white">
          {badge}
        </span>
      )}
    </button>
  );
}

/** Primary navigation: one icon per area, plus search and theme at the bottom. */
export function IconRail({
  section,
  onSection,
  openSessions,
  theme,
  onTheme,
  onPalette,
}: {
  section: Section;
  onSection: (s: Section) => void;
  openSessions: number;
  theme: Theme;
  onTheme: (t: Theme) => void;
  onPalette: () => void;
}) {
  const nextTheme: Record<Theme, Theme> = { system: "light", light: "dark", dark: "system" };
  const ThemeIcon = theme === "light" ? Sun : theme === "dark" ? Moon : Monitor;
  return (
    <nav aria-label="Main" className="flex w-[52px] shrink-0 flex-col items-center gap-1 border-r border-border bg-card/70 py-2">
      <div className="mb-2 flex h-8 items-center" title="Strata">
        <StrataMark />
      </div>
      {ITEMS.map((it) => (
        <RailButton
          key={it.section}
          label={it.label}
          icon={it.icon}
          active={section === it.section}
          badge={it.section === "db" ? openSessions : undefined}
          onClick={() => onSection(it.section)}
        />
      ))}
      <div className="flex-1" />
      <NotificationBell />
      <RailButton label="Search and commands (⌘K)" icon={Search} onClick={onPalette} />
      <RailButton label={`Theme: ${theme} (click to change)`} icon={ThemeIcon} onClick={() => onTheme(nextTheme[theme])} />
    </nav>
  );
}
