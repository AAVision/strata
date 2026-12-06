import { Badge } from "@/components/ui/badge";
import type { Claim } from "@/lib/api";

/** Every engine statement is a claim: OBSERVED (solid) or INFERRED (dashed), with evidence. */
export function ClaimList({ claims, empty }: { claims: Claim[]; empty?: string }) {
  if (claims.length === 0) {
    return <p className="text-muted-foreground">{empty ?? "No claims."}</p>;
  }
  return (
    <ul className="divide-y divide-border">
      {claims.map((c) => (
        <li key={c.id} className="flex items-start gap-2 py-1.5">
          <Badge tone={c.status === "OBSERVED" ? "observed" : "inferred"} className="mt-0.5 shrink-0">
            {c.status}
          </Badge>
          <div className="min-w-0 flex-1">
            <div>{c.statement}</div>
            <div className="mt-0.5 flex flex-wrap gap-x-3 text-[11px] text-muted-foreground">
              {c.status === "INFERRED" && <span>confidence {(c.confidence * 100).toFixed(0)}% (heuristic)</span>}
              {c.evidence.map((e, i) => (
                <span key={i} className="font-mono">
                  {String(e.query_id ?? e.type)}
                  {typeof e.description === "string" ? `: ${e.description}` : ""}
                </span>
              ))}
              {c.caveats.map((cv) => (
                <span key={cv} className="text-warn">
                  {cv}
                </span>
              ))}
            </div>
          </div>
        </li>
      ))}
    </ul>
  );
}
