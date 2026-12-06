import { useEffect, useState } from "react";
import { CheckCircle2, XCircle } from "lucide-react";
import { api, type GuardResult } from "@/lib/api";
import { cn } from "@/lib/utils";

const EXAMPLES = [
  "SELECT status, count(*) FROM shop.orders GROUP BY 1",
  "SELECT 1; DELETE FROM shop.orders",
  "EXPLAIN (ANALYZE) SELECT * FROM shop.orders",
  "SELECT pg_terminate_backend(1234)",
  "WITH d AS (DELETE FROM shop.orders RETURNING *) SELECT * FROM d",
];

/** Offline check against layer 4 (the SQL guard). Nothing is sent to any database. */
export function GuardPanel() {
  const [sql, setSql] = useState(EXAMPLES[0] ?? "");
  const [result, setResult] = useState<GuardResult | null>(null);

  useEffect(() => {
    const t = setTimeout(() => {
      if (sql.trim() === "") return setResult(null);
      api.checkSql(sql).then(setResult).catch(() => setResult(null));
    }, 150);
    return () => clearTimeout(t);
  }, [sql]);

  return (
    <div className="h-full overflow-auto p-6">
      <p className="mb-3 max-w-2xl text-muted-foreground">
        Every statement StrataDB sends must pass this guard: one <span className="font-mono">SELECT</span> (or{" "}
        <span className="font-mono">EXPLAIN</span> without ANALYZE), approved functions only, no locking clauses. This
        page checks text offline: nothing is executed, and there is no way to run your own SQL against the database.
      </p>
      <textarea
        value={sql}
        onChange={(e) => setSql(e.target.value)}
        spellCheck={false}
        rows={6}
        className="w-full max-w-3xl rounded-md border border-border bg-card p-3 font-mono text-xs"
        aria-label="SQL to check"
      />
      {result && (
        <div
          className={cn(
            "mt-3 flex max-w-3xl items-start gap-2 rounded-md border px-3 py-2",
            result.accepted ? "border-ok/40 bg-ok/5 text-ok" : "border-bad/40 bg-bad/5 text-bad",
          )}
        >
          {result.accepted ? <CheckCircle2 className="mt-0.5 size-4" /> : <XCircle className="mt-0.5 size-4" />}
          <span>{result.accepted ? "Accepted: a single read-only statement with allowed functions." : `Rejected: ${result.reason}`}</span>
        </div>
      )}
      <div className="mt-5 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">Try</div>
      <ul className="mt-1 space-y-1">
        {EXAMPLES.map((e) => (
          <li key={e}>
            <button onClick={() => setSql(e)} className="font-mono text-xs text-muted-foreground hover:text-foreground">
              {e}
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
