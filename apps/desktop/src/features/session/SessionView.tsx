import { Database, Ghost, Layers, ShieldCheck, TableProperties, Unplug } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { SafetyPanel } from "@/features/safety/SafetyPanel";
import { SchemaPanel } from "@/features/schema/SchemaPanel";
import { DigSitePanel } from "@/features/digsite/DigSitePanel";
import { GuardPanel } from "@/features/guard/GuardPanel";
import { SeancePanel } from "@/features/seance/SeancePanel";
import type { SessionView as Session } from "@/lib/api";

export function SessionView({ session, onDisconnect }: { session: Session; onDisconnect: () => void }) {
  return (
    <Tabs defaultValue="safety" className="flex h-full min-h-0 flex-col">
      <header className="flex items-center gap-3 border-b border-border px-4">
        <Database className="size-4 text-accent" />
        <div className="min-w-0">
          <div className="truncate font-medium">{session.label}</div>
          <div className="truncate font-mono text-[11px] text-muted-foreground">
            {session.user}@{session.host}:{session.port}/{session.dbname}
          </div>
        </div>
        <Badge tone="ok" title="default_transaction_read_only, READ ONLY transactions, SQL guard, timeouts">
          read-only
        </Badge>
        <TabsList className="ml-6">
          <TabsTrigger value="safety">
            <span className="inline-flex items-center gap-1.5">
              <ShieldCheck className="size-3.5" /> Safety
            </span>
          </TabsTrigger>
          <TabsTrigger value="schema">
            <span className="inline-flex items-center gap-1.5">
              <TableProperties className="size-3.5" /> Schema
            </span>
          </TabsTrigger>
          <TabsTrigger value="digsite">
            <span className="inline-flex items-center gap-1.5">
              <Layers className="size-3.5" /> Dig Site
            </span>
          </TabsTrigger>
          <TabsTrigger value="seance">
            <span className="inline-flex items-center gap-1.5">
              <Ghost className="size-3.5" /> Séance
            </span>
          </TabsTrigger>
          <TabsTrigger value="guard">SQL guard</TabsTrigger>
        </TabsList>
        <div className="flex-1" />
        <Button variant="ghost" size="sm" onClick={onDisconnect}>
          <Unplug /> Disconnect
        </Button>
      </header>
      <TabsContent value="safety">
        <SafetyPanel sessionId={session.session_id} />
      </TabsContent>
      <TabsContent value="schema">
        <SchemaPanel sessionId={session.session_id} />
      </TabsContent>
      <TabsContent value="digsite">
        <DigSitePanel sessionId={session.session_id} />
      </TabsContent>
      <TabsContent value="seance">
        <SeancePanel sessionId={session.session_id} />
      </TabsContent>
      <TabsContent value="guard">
        <GuardPanel />
      </TabsContent>
    </Tabs>
  );
}
