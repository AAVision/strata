import { useCallback, useEffect } from "react";
import { ChevronRight, Ghost, GitMerge, Layers, ShieldCheck, TableProperties, TerminalSquare, Unplug } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/page";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { SafetyPanel } from "@/features/safety/SafetyPanel";
import { SchemaPanel } from "@/features/schema/SchemaPanel";
import { DigSitePanel } from "@/features/digsite/DigSitePanel";
import { GuardPanel } from "@/features/guard/GuardPanel";
import { SeancePanel } from "@/features/seance/SeancePanel";
import { MigrateTab } from "@/features/migrate/MigrateTab";
import { api, type SessionView as Session } from "@/lib/api";

export type SessionTab = "safety" | "schema" | "digsite" | "seance" | "migrate" | "guard";

export const SESSION_TABS: { value: SessionTab; label: string; icon: LucideIcon; hint: string }[] = [
  { value: "safety", label: "Safety", icon: ShieldCheck, hint: "Read-only checks and connection facts" },
  { value: "schema", label: "Schema", icon: TableProperties, hint: "Tables, keys and the relationship map" },
  { value: "digsite", label: "Dig Site", icon: Layers, hint: "Eras: when the data's shape changed" },
  { value: "seance", label: "Séance", icon: Ghost, hint: "The biography of one row" },
  { value: "migrate", label: "Migrate", icon: GitMerge, hint: "Find every copy of a column's values and make them agree, with checked SQL" },
  { value: "guard", label: "SQL guard", icon: TerminalSquare, hint: "Check what the read-only guard accepts" },
];

export function SessionView({
  session,
  visible,
  tab,
  onTab,
  onDisconnect,
}: {
  session: Session;
  /** Hidden sessions stay mounted; only the visible one takes shortcuts. */
  visible: boolean;
  tab: SessionTab;
  onTab: (t: SessionTab) => void;
  onDisconnect: () => void;
}) {
  const loadSchema = useCallback(() => api.discoverSchema(session.session_id), [session.session_id]);

  // ⌘1–5 / Ctrl+1–5 switch tabs.
  useEffect(() => {
    if (!visible) return;
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
      const t = SESSION_TABS[Number(e.key) - 1];
      if (!/^[1-6]$/.test(e.key) || !t) return;
      e.preventDefault();
      onTab(t.value);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onTab, visible]);

  return (
    <Tabs value={tab} onValueChange={(v) => onTab(v as SessionTab)} className="flex h-full min-h-0 flex-col">
      <header className="border-b border-border">
        <div className="flex items-center gap-2 px-4 pt-2 text-[11px] text-muted-foreground">
          <span>Databases</span>
          <ChevronRight className="size-3" aria-hidden />
          <span className="font-medium text-foreground">{session.label}</span>
          <span className="ml-1 truncate font-mono">
            {session.user}@{session.host}:{session.port}/{session.dbname}
          </span>
          <Badge tone="ok" className="ml-1" title="default_transaction_read_only, READ ONLY transactions, SQL guard, timeouts">
            read-only
          </Badge>
          <div className="flex-1" />
          <Button variant="ghost" size="sm" className="h-6" onClick={onDisconnect}>
            <Unplug /> Disconnect
          </Button>
        </div>
        <TabsList className="px-2">
          {SESSION_TABS.map((t, i) => (
            <TabsTrigger key={t.value} value={t.value} title={`${t.hint} (⌘${i + 1})`}>
              <span className="inline-flex items-center gap-1.5">
                <t.icon className="size-3.5" aria-hidden /> {t.label}
                <span className="hidden opacity-70 2xl:inline">
                  <Kbd>⌘{i + 1}</Kbd>
                </span>
              </span>
            </TabsTrigger>
          ))}
        </TabsList>
      </header>
      <TabsContent value="safety">
        <SafetyPanel sessionId={session.session_id} />
      </TabsContent>
      <TabsContent value="schema">
        <SchemaPanel load={loadSchema} />
      </TabsContent>
      <TabsContent value="digsite">
        <DigSitePanel sessionId={session.session_id} />
      </TabsContent>
      <TabsContent value="seance">
        <SeancePanel sessionId={session.session_id} />
      </TabsContent>
      {/* Kept mounted so a half-finished migration survives switching tabs. */}
      <TabsContent value="migrate" forceMount className="data-[state=inactive]:hidden">
        <MigrateTab sessionId={session.session_id} />
      </TabsContent>
      <TabsContent value="guard">
        <GuardPanel />
      </TabsContent>
    </Tabs>
  );
}
