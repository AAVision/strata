import { Layers } from "lucide-react";

/**
 * Placeholder until the era engine (Phase 2) exists. Deliberately draws no
 * strata: the Dig Site only ever renders real, evidence-backed boundaries.
 */
export function DigSitePanel() {
  return (
    <div className="flex h-full items-center justify-center p-8">
      <div className="max-w-md text-center">
        <div className="mx-auto mb-4 flex h-28 w-16 flex-col overflow-hidden rounded-md border border-dashed border-border">
          {[0, 1, 2, 3, 4, 5].map((i) => (
            <div key={i} className="flex-1 border-b border-dashed border-border last:border-b-0" />
          ))}
        </div>
        <div className="mb-1 flex items-center justify-center gap-2 font-medium">
          <Layers className="size-4 text-accent" /> No core samples yet
        </div>
        <p className="text-muted-foreground">
          The Dig Site shows eras (ranges where data conventions changed) as core samples. Era detection is Phase 2 of
          the roadmap; until it runs on a table, nothing is drawn here. StrataDB never shows invented strata.
        </p>
      </div>
    </div>
  );
}
