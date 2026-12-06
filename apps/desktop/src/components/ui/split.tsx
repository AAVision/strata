import { useEffect, useRef, useState } from "react";
import { cn } from "@/lib/utils";

function load(key: string, fallback: number): number {
  try {
    const v = Number(localStorage.getItem(`strata.split.${key}`));
    return Number.isFinite(v) && v > 0 ? v : fallback;
  } catch {
    return fallback;
  }
}

/**
 * A side panel with a draggable edge. `side="left"`: the panel is on the left
 * and its right edge drags; `side="right"`: the reverse. Width is remembered
 * per `storageKey`; double-click the handle to reset.
 */
export function ResizablePanel({
  storageKey,
  side,
  initial,
  min,
  max,
  className,
  children,
}: {
  storageKey: string;
  side: "left" | "right";
  initial: number;
  min: number;
  max: number;
  className?: string;
  children: React.ReactNode;
}) {
  const [width, setWidth] = useState(() => Math.min(max, Math.max(min, load(storageKey, initial))));
  const drag = useRef<{ x: number; w: number } | null>(null);

  useEffect(() => {
    try {
      localStorage.setItem(`strata.split.${storageKey}`, String(width));
    } catch {
      /* storage unavailable */
    }
  }, [storageKey, width]);

  useEffect(() => {
    const move = (e: PointerEvent) => {
      const d = drag.current;
      if (!d) return;
      const dx = side === "left" ? e.clientX - d.x : d.x - e.clientX;
      setWidth(Math.min(max, Math.max(min, d.w + dx)));
    };
    const up = () => {
      drag.current = null;
      document.body.style.cursor = "";
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
  }, [side, min, max]);

  const handle = (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-valuenow={width}
      tabIndex={0}
      title="Drag to resize · double-click to reset"
      onPointerDown={(e) => {
        drag.current = { x: e.clientX, w: width };
        document.body.style.cursor = "col-resize";
      }}
      onDoubleClick={() => setWidth(initial)}
      onKeyDown={(e) => {
        if (e.key === "ArrowLeft") setWidth((w) => Math.max(min, w + (side === "left" ? -16 : 16)));
        if (e.key === "ArrowRight") setWidth((w) => Math.min(max, w + (side === "left" ? 16 : -16)));
      }}
      className={cn(
        "absolute top-0 z-20 h-full w-1.5 cursor-col-resize transition-colors hover:bg-accent/40 focus-visible:bg-accent/40 focus-visible:outline-none",
        side === "left" ? "-right-[3px]" : "-left-[3px]",
      )}
    />
  );
  return (
    <div className={cn("relative shrink-0", className)} style={{ width }}>
      {children}
      {handle}
    </div>
  );
}
