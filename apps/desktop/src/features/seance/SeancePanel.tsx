import { useCallback, useState } from "react";
import { Eye, EyeOff, Ghost, Loader2, Search } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Label } from "@/components/ui/input";
import { ClaimList } from "@/components/ClaimList";
import { errorMessage } from "@/lib/api";
import { satellites } from "@/lib/satellites";
import { seanceApi, type Biography } from "@/lib/seanceApi";
import { useCommand } from "@/lib/useCommand";

const RELIABILITY_TONE = { USABLE: "ok", REWRITTEN_POSSIBLE: "warn", BULK_LOADED: "warn", HORIZON_OLD: "bad" } as const;

function Satellites({ bio }: { bio: Biography }) {
  const s = satellites(bio.links);
  if (bio.links.length === 0) {
    return <p className="text-muted-foreground">No linked rows were found or checked (see "Not checked" below).</p>;
  }
  return (
    <svg viewBox={`0 0 ${s.width} ${s.height}`} className="w-full" role="img" aria-label="Linked rows">
      {s.nodes.map((n) => (
        <line
          key={`e-${n.id}`}
          x1={s.centre.x}
          y1={s.centre.y}
          x2={n.x}
          y2={n.y}
          stroke={n.missing ? "var(--bad)" : n.mate ? "var(--accent)" : "var(--border)"}
          strokeWidth={n.mate ? 2.5 : 1.5}
          strokeDasharray={n.inferred || n.missing ? "5 4" : undefined}
        />
      ))}
      <g>
        <rect x={s.centre.x - 90} y={s.centre.y - 22} width={180} height={44} rx={8} fill="var(--primary)" />
        <text x={s.centre.x} y={s.centre.y - 4} textAnchor="middle" fontSize={12} fill="var(--primary-foreground)" fontWeight={600}>
          {bio.table}
        </text>
        <text x={s.centre.x} y={s.centre.y + 12} textAnchor="middle" fontSize={10} fill="var(--primary-foreground)" fontFamily="ui-monospace, monospace">
          {bio.pk.map(([k, v]) => `${k}=${v}`).join(", ")}
        </text>
      </g>
      {s.nodes.map((n) => (
        <g key={n.id}>
          <rect
            x={n.x - 95}
            y={n.y - 18}
            width={190}
            height={36}
            rx={6}
            fill="var(--card)"
            stroke={n.missing ? "var(--bad)" : n.mate ? "var(--accent)" : "var(--border)"}
            strokeWidth={n.mate ? 2 : 1}
            strokeDasharray={n.inferred || n.missing ? "4 3" : undefined}
          />
          <text x={n.x} y={n.y - 3} textAnchor="middle" fontSize={11} fill="var(--foreground)">
            {n.label}
          </text>
          <text x={n.x} y={n.y + 11} textAnchor="middle" fontSize={10} fill={n.missing ? "var(--bad)" : "var(--muted-foreground)"} fontFamily="ui-monospace, monospace">
            {n.sub}
            {n.mate ? " · same xmin" : ""}
          </text>
        </g>
      ))}
      <text x={110} y={14} textAnchor="middle" fontSize={10} fill="var(--muted-foreground)">
        parents
      </text>
      <text x={s.width - 110} y={14} textAnchor="middle" fontSize={10} fill="var(--muted-foreground)">
        children
      </text>
    </svg>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="rounded-lg border border-border bg-card p-4">
      <h3 className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">{title}</h3>
      {children}
    </section>
  );
}

/** Séance: the biography of one row, from the database alone. */
export function SeancePanel({ sessionId }: { sessionId: string }) {
  const loadTables = useCallback(() => seanceApi.tables(sessionId), [sessionId]);
  const tables = useCommand(loadTables);
  const [table, setTable] = useState("");
  const [pk, setPk] = useState<string[]>([]);
  const [bio, setBio] = useState<Biography | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [revealed, setRevealed] = useState<Record<string, string | null>>({});

  const current = tables.data?.find((t) => t.table === table) ?? null;

  async function summon(e: React.FormEvent) {
    e.preventDefault();
    if (!current) return;
    setBusy(true);
    setError(null);
    setRevealed({});
    try {
      setBio(await seanceApi.summon(sessionId, current.table, pk.slice(0, current.pk.length)));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  async function reveal(column: string) {
    if (!bio) return;
    if (column in revealed) {
      setRevealed(({ [column]: _drop, ...rest }) => rest);
      return;
    }
    try {
      const v = await seanceApi.reveal(sessionId, bio.table, bio.pk.map((p) => p[1]), column);
      setRevealed((r) => ({ ...r, [column]: v }));
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  return (
    <div className="h-full overflow-auto">
      <div className="mx-auto max-w-5xl space-y-4 p-5">
        <form onSubmit={summon} className="flex flex-wrap items-end gap-3 rounded-lg border border-border bg-card p-4">
          <Ghost className="mb-2 size-5 text-accent" />
          <div className="space-y-1.5">
            <Label htmlFor="seance-table">Table</Label>
            <select
              id="seance-table"
              className="h-9 min-w-56 rounded-md border border-border bg-card px-2 text-sm"
              value={table}
              onChange={(e) => {
                setTable(e.target.value);
                setPk([]);
              }}
            >
              <option value="">{tables.loading ? "loading…" : "choose a table with a primary key"}</option>
              {tables.data?.map((t) => (
                <option key={t.table} value={t.table}>
                  {t.table}
                </option>
              ))}
            </select>
          </div>
          {current?.pk.map((k, i) => (
            <div key={k} className="space-y-1.5">
              <Label htmlFor={`pk-${k}`}>
                {k} <span className="font-normal normal-case text-muted-foreground">({current.pk_types[i]})</span>
              </Label>
              <Input
                id={`pk-${k}`}
                className="w-56 font-mono"
                value={pk[i] ?? ""}
                onChange={(e) => {
                  const next = [...pk];
                  next[i] = e.target.value;
                  setPk(next);
                }}
              />
            </div>
          ))}
          <Button type="submit" disabled={!current || busy || current.pk.some((_, i) => !pk[i]?.trim())}>
            {busy ? <Loader2 className="animate-spin" /> : <Search />} Summon
          </Button>
          <p className="basis-full text-[11px] text-muted-foreground">
            Read-only lookups by primary and foreign key (indexed only). Values are masked; reveal one field at a time, for this
            session only. Nothing about the row is saved.
          </p>
        </form>

        {(error ?? tables.error) && (
          <div className="rounded-md border border-bad/40 bg-bad/5 px-3 py-2 text-xs text-bad">{error ?? tables.error}</div>
        )}

        {bio && !bio.found && (
          <Section title="Result">
            <ClaimList claims={bio.claims} />
          </Section>
        )}

        {bio?.found && (
          <>
            <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
              <span className="font-mono text-foreground">
                {bio.table} {bio.pk.map(([k, v]) => `${k}=${v}`).join(", ")}
              </span>
              <span>
                {bio.stats.queries} queries · {bio.stats.millis} ms
              </span>
              {bio.reliability && (
                <Badge tone={RELIABILITY_TONE[bio.reliability.class]} title={bio.reliability.reason}>
                  xmin {bio.reliability.class.toLowerCase().replace("_", " ")}
                </Badge>
              )}
              <span title={bio.commit_ts_note}>committed: {bio.commit_ts ?? "unknown"}</span>
            </div>

            <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.3fr)]">
              <Section title="Row (masked)">
                <table className="w-full text-xs">
                  <tbody>
                    {bio.fields.map((f) => (
                      <tr key={f.name} className="border-b border-border/60 last:border-0">
                        <td className="py-1 pr-2 align-top font-mono text-muted-foreground">{f.name}</td>
                        <td className="break-all py-1 font-mono">
                          {f.name in revealed ? (revealed[f.name] ?? "NULL") : f.masked}
                        </td>
                        <td className="w-6 py-1 text-right align-top">
                          {!f.is_null && (
                            <button
                              className="text-muted-foreground hover:text-foreground"
                              title={f.name in revealed ? "Hide" : "Reveal this field (fetched live, not stored)"}
                              onClick={() => void reveal(f.name)}
                            >
                              {f.name in revealed ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
                            </button>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </Section>
              <Section title="Timeline">
                {bio.timeline.length === 0 && <p className="text-muted-foreground">No timed events (no time axis and no commit timestamps).</p>}
                <ol className="relative space-y-2 border-l border-border pl-4">
                  {bio.timeline.map((e, i) => (
                    <li key={i} className="text-xs">
                      <span className="absolute -left-[4.5px] mt-1 size-2 rounded-full bg-accent" />
                      <div className="font-mono text-[11px] text-muted-foreground">{e.at ?? "(no time)"}</div>
                      <div>
                        <Badge tone={e.status === "OBSERVED" ? "observed" : "inferred"} className="mr-1.5">
                          {e.status}
                        </Badge>
                        {e.label}
                      </div>
                    </li>
                  ))}
                </ol>
              </Section>
            </div>

            <Section title="Linked rows">
              <Satellites bio={bio} />
              <p className="mt-1 text-[11px] text-muted-foreground">
                Solid: declared foreign keys (OBSERVED). Dashed: implicit links by column name (INFERRED). Red: a referenced row that
                does not exist. Ochre: same xmin as this row (written by the same transaction, if xmin is usable).
              </p>
            </Section>

            <Section title="Claims">
              <ClaimList claims={bio.claims} />
            </Section>

            {(bio.not_checked.length > 0 || bio.siblings.length > 0 || bio.eras.length > 0) && (
              <div className="grid gap-4 lg:grid-cols-3">
                <Section title="Not checked">
                  {bio.not_checked.length === 0 && <p className="text-muted-foreground">–</p>}
                  <ul className="space-y-1 text-xs">
                    {bio.not_checked.map((n) => (
                      <li key={`${n.table}-${n.via}`}>
                        <span className="font-mono">{n.table}</span> <span className="text-muted-foreground">({n.relation})</span>: {n.reason}
                      </li>
                    ))}
                  </ul>
                </Section>
                <Section title="Expected siblings">
                  {bio.siblings.length === 0 && <p className="text-muted-foreground">–</p>}
                  <ul className="space-y-1 text-xs">
                    {bio.siblings.map((s) => (
                      <li key={s.child_table} className={s.suspicious ? "text-warn" : ""}>
                        <span className="font-mono">{s.child_table}</span>: {s.reason}
                      </li>
                    ))}
                  </ul>
                </Section>
                <Section title="Eras">
                  {bio.eras.length === 0 && <p className="text-muted-foreground">–</p>}
                  <ul className="space-y-1 text-xs">
                    {bio.eras.map((e) => (
                      <li key={e.boundary} className={e.convention.startsWith("violates") ? "text-warn" : ""}>
                        {e.boundary}: {e.side} ({e.lo_label.slice(0, 10)}), {e.convention.replace("_", " ")}
                        {e.note ? ` · ${e.note}` : ""}
                      </li>
                    ))}
                  </ul>
                </Section>
              </div>
            )}

            <Section title="Limits">
              <ul className="space-y-0.5 text-xs text-muted-foreground">
                {bio.limits.map((l) => (
                  <li key={l}>· {l}</li>
                ))}
              </ul>
            </Section>
          </>
        )}
      </div>
    </div>
  );
}
