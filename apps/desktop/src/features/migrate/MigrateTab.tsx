import { useState } from "react";
import { Bug, Mail } from "lucide-react";
import { Segmented } from "@/components/ui/page";
import { MigratePanel } from "./MigratePanel";
import { SpiderPanel } from "./spider/SpiderPanel";

type Mode = "any" | "email";

/**
 * The Migrate tab: any column (column spider + generic plan), or emails
 * (special email rules). Both stay mounted so switching keeps their state.
 */
export function MigrateTab({ sessionId }: { sessionId: string }) {
  const [mode, setMode] = useState<Mode>("any");
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex flex-wrap items-center gap-3 border-b border-border px-4 py-2">
        <div className="min-w-0 flex-1">
          <div className="text-sm font-medium">Migrate</div>
          <div className="text-[11px] text-muted-foreground">
            Find every copy of a column's values across the database, see exactly how they differ, and get checked SQL that makes them agree.
            Strata only reads: you review and run the SQL.
          </div>
        </div>
        <Segmented<Mode>
          value={mode}
          onChange={setMode}
          options={[
            { value: "any", label: <><Bug className="size-3.5" /> Any column</>, title: "Pick a column; the spider finds every copy" },
            { value: "email", label: <><Mail className="size-3.5" /> Emails</>, title: "Email-specific cleaning rules" },
          ]}
        />
      </div>
      <div className={mode === "any" ? "min-h-0 flex-1" : "hidden"}>
        <SpiderPanel sessionId={sessionId} />
      </div>
      <div className={mode === "email" ? "min-h-0 flex-1" : "hidden"}>
        <MigratePanel sessionId={sessionId} />
      </div>
    </div>
  );
}
