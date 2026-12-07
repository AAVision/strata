import { useState } from "react";
import { ChevronDown, GraduationCap } from "lucide-react";
import { cn } from "@/lib/utils";

const KEY = "strata.digsite.howto.open";

function readOpen(): boolean {
  try {
    return localStorage.getItem(KEY) !== "0";
  } catch {
    return true;
  }
}

/** A tiny drawing of two table rows with each mark the canvas uses, labelled. */
function Sketch() {
  return (
    <svg viewBox="0 0 520 150" className="w-full max-w-xl" role="img" aria-label="Example: two tables on a timeline with a change point, a gradual change, an oddity and a shared change">
      <defs>
        <pattern id="howto-hatch" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
          <line x1="0" y1="0" x2="0" y2="6" className="stroke-inferred/50" strokeWidth="2" />
        </pattern>
      </defs>
      {/* shared change band */}
      <rect x="300" y="18" width="22" height="82" fill="url(#howto-hatch)" />
      {/* rows */}
      {[0, 1].map((r) => (
        <g key={r} transform={`translate(0 ${24 + r * 42})`}>
          <text x="0" y="18" className="fill-muted-foreground font-mono" fontSize="11">
            {r === 0 ? "orders" : "payments"}
          </text>
          <rect x="70" y="4" width="230" height="22" rx="3" className="fill-accent/20" />
          <rect x="300" y="4" width="200" height="22" rx="3" className="fill-accent/60" />
          <text x="185" y="19" textAnchor="middle" className="fill-foreground/70" fontSize="9">
            era 1
          </text>
          <text x="400" y="19" textAnchor="middle" className="fill-background" fontSize="9">
            era 2
          </text>
        </g>
      ))}
      {/* sudden change */}
      <line x1="311" y1="22" x2="311" y2="96" className="stroke-foreground" strokeWidth="1.5" />
      {/* gradual change on row 1 */}
      <line x1="160" y1="66" x2="160" y2="92" className="stroke-foreground" strokeWidth="1.5" strokeDasharray="3 3" />
      {/* oddity */}
      <circle cx="230" cy="39" r="4" className="fill-observed" />
      {/* axis */}
      <line x1="70" y1="108" x2="500" y2="108" className="stroke-border" />
      <text x="70" y="122" className="fill-muted-foreground" fontSize="10">
        older rows
      </text>
      <text x="500" y="122" textAnchor="end" className="fill-muted-foreground" fontSize="10">
        newer rows →
      </text>
      {/* callouts */}
      <text x="311" y="142" textAnchor="middle" className="fill-foreground" fontSize="10">
        change point (same moment in both)
      </text>
      <text x="160" y="142" textAnchor="middle" className="fill-foreground" fontSize="10">
        gradual change
      </text>
      <text x="230" y="14" textAnchor="middle" className="fill-foreground" fontSize="10">
        one-off oddity
      </text>
    </svg>
  );
}

const TERMS: { term: string; plain: string }[] = [
  { term: "Era", plain: "A stretch of time where a table's rows all look alike: same values, same formats, same empty columns." },
  { term: "Change point", plain: "The moment one era ends and the next begins. Usually a deploy, a migration or a new feature." },
  { term: "Gradual change", plain: "Old and new styles are mixed for a while, like a slow rollout or a backfill." },
  { term: "One-off oddity", plain: "A single short stretch that looks different, then things go back to normal. Often an incident or a bulk import." },
  { term: "Shared change", plain: "Change points in several tables at the same moment. A strong hint that one release touched them all." },
];

/** "How to read this" card for people new to the Dig Site. Remembers if it was closed. */
export function HowToRead() {
  const [open, setOpen] = useState(readOpen);
  function toggle() {
    const next = !open;
    setOpen(next);
    try {
      localStorage.setItem(KEY, next ? "1" : "0");
    } catch {
      /* storage unavailable: the card just won't remember */
    }
  }
  return (
    <div className="rounded-lg border border-border bg-card">
      <button className="flex w-full items-center gap-2 px-3 py-2 text-left text-xs font-semibold" onClick={toggle} aria-expanded={open}>
        <GraduationCap className="size-4 text-accent" />
        How to read the Dig Site
        <span className="font-normal text-muted-foreground">· 1 minute</span>
        <ChevronDown className={cn("ml-auto size-4 text-muted-foreground transition-transform", open && "rotate-180")} />
      </button>
      {open && (
        <div className="space-y-3 border-t border-border px-3 py-3 text-xs">
          <p>
            Each row is one table. Time runs left to right, from the oldest rows to the newest. The colour changes where the
            data started to look different. Click any mark to see exactly what changed.
          </p>
          <Sketch />
          <dl className="grid gap-x-4 gap-y-1.5 sm:grid-cols-[auto_1fr]">
            {TERMS.map((t) => (
              <div key={t.term} className="contents">
                <dt className="font-medium">{t.term}</dt>
                <dd className="text-muted-foreground">{t.plain}</dd>
              </div>
            ))}
          </dl>
          <p className="text-muted-foreground">
            The Dig Site tells you <span className="text-foreground">what</span> changed and <span className="text-foreground">when</span>,
            never why. To find out why, check your deploy history or migrations around that date, or open a row from each side in Séance.
          </p>
        </div>
      )}
    </div>
  );
}
