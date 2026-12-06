import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "@/lib/utils";

const badgeVariants = cva(
  "inline-flex items-center gap-1 rounded px-1.5 py-px text-[10px] font-semibold uppercase tracking-wide",
  {
    variants: {
      tone: {
        neutral: "bg-muted text-muted-foreground",
        ok: "bg-ok/12 text-ok",
        warn: "bg-warn/12 text-warn",
        bad: "bg-bad/12 text-bad",
        // OBSERVED: solid outline. INFERRED: dashed outline (docs/evidence-model.md).
        observed: "border border-observed/60 text-observed",
        inferred: "border border-dashed border-inferred/70 text-inferred",
      },
    },
    defaultVariants: { tone: "neutral" },
  },
);

export function Badge({
  className,
  tone,
  ...props
}: React.HTMLAttributes<HTMLSpanElement> & VariantProps<typeof badgeVariants>) {
  return <span className={cn(badgeVariants({ tone }), className)} {...props} />;
}
