import { Cloud } from "lucide-react";
import type { SourceView as Source } from "@/lib/logsApi";
import { AddSourceForm } from "./AddSourceForm";
import type { LinkTarget } from "@/features/evidence/ResultView";
import { SourceView } from "./SourceView";

interface Props {
  mock: string | null;
  active: Source | null;
  onSaved: (s: Source) => void;
  onDeleted: () => void;
  targets: LinkTarget[];
}

export function LogsHome({ mock, active, onSaved, onDeleted, targets }: Props) {
  if (active) return <SourceView key={active.name} source={active} mock={mock} onDeleted={onDeleted} targets={targets} />;
  return (
    <div className="h-full overflow-auto">
      <div className="mx-auto max-w-2xl px-6 py-10">
        <h1 className="mb-1 flex items-center gap-2 text-lg font-semibold">
          <Cloud className="size-5 text-accent" /> Add a CloudWatch Logs source
        </h1>
        {mock && (
          <p className="mb-4 rounded-md border border-warn/50 bg-warn/10 px-3 py-2 text-xs text-warn">
            STRATA_CW_ENDPOINT is set: every CloudWatch source talks to the local mock at {mock} with fake
            credentials and synthetic data. Unset it to use real AWS.
          </p>
        )}
        <p className="mb-6 text-muted-foreground">
          Uses your existing AWS setup (profiles, SSO, assumed roles) or access keys you paste. Errors are fingerprinted into incidents,
          messages into patterns, request and trace ids are extracted, and secrets are redacted on screen by default.
        </p>
        <div className="rounded-lg border border-border bg-card p-5">
          <AddSourceForm onSaved={onSaved} />
        </div>
        <p className="mt-4 text-[11px] text-muted-foreground">
          Minimal IAM permissions: logs:DescribeLogGroups, logs:FilterLogEvents, and for Insights logs:StartQuery,
          logs:GetQueryResults, logs:StopQuery. See TESTING.md §5.1.
        </p>
      </div>
    </div>
  );
}
