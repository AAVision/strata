import { useCallback, useEffect, useState, type RefObject } from "react";

export interface VisibleRange {
  start: number;
  end: number; // exclusive
  offsetTop: number;
  totalHeight: number;
}

/** Pure: which rows of a fixed-height list are visible (plus overscan). */
export function computeRange(
  itemCount: number,
  rowHeight: number,
  scrollTop: number,
  viewportHeight: number,
  overscan = 8,
): VisibleRange {
  const totalHeight = Math.max(0, itemCount * rowHeight);
  if (itemCount <= 0 || rowHeight <= 0) return { start: 0, end: 0, offsetTop: 0, totalHeight };
  const first = Math.floor(Math.max(0, scrollTop) / rowHeight);
  const visible = Math.ceil(Math.max(0, viewportHeight) / rowHeight) + 1;
  const start = Math.max(0, first - overscan);
  const end = Math.min(itemCount, first + visible + overscan);
  return { start, end, offsetTop: start * rowHeight, totalHeight };
}

/** Virtualize a fixed-height list inside a scroll container. */
export function useVirtualRows(
  ref: RefObject<HTMLElement | null>,
  itemCount: number,
  rowHeight: number,
): VisibleRange {
  const [view, setView] = useState({ scrollTop: 0, height: 600 });
  const update = useCallback(() => {
    const el = ref.current;
    if (el) setView({ scrollTop: el.scrollTop, height: el.clientHeight });
  }, [ref]);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    let frame = 0;
    const onScroll = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(update);
    };
    const ro = new ResizeObserver(onScroll);
    el.addEventListener("scroll", onScroll, { passive: true });
    ro.observe(el);
    update();
    return () => {
      cancelAnimationFrame(frame);
      el.removeEventListener("scroll", onScroll);
      ro.disconnect();
    };
  }, [ref, update]);
  return computeRange(itemCount, rowHeight, view.scrollTop, view.height);
}
