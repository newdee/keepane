import { type CSSProperties, type KeyboardEvent, type PointerEvent, useCallback, useLayoutEffect, useRef, useState } from "react";
import { t } from "../i18n";

// A side column the user can make wider or narrower on a wide page: its
// border dragged, or moved with the arrow keys when focused; a double click
// gives its own width back. Each browser keeps its own widths (a phone and a
// computer differ), under `keepane-w-<name>`.

/** A column: where its width is kept, its own width, and how narrow or wide it may be. */
export type Column = { name: string; width: number; min: number; max: number };

/** The step of an arrow key (with Shift: four of them). */
const STEP = 16;

const keyOf = (c: Column) => `keepane-w-${c.name}`;

/** A kept width, held to the column's bounds; none kept: null. */
function kept(c: Column): number | null {
  const n = Number(localStorage.getItem(keyOf(c)));
  return Number.isFinite(n) && n > 0 ? Math.min(c.max, Math.max(c.min, n)) : null;
}

/** The column's width as the user left it (null: its own), and a setter
 *  that keeps it (null: forget it). */
export function useColumnWidth(c: Column): [number | null, (w: number | null) => void] {
  const [width, setWidth] = useState<number | null>(() => kept(c));
  const set = useCallback(
    (w: number | null) => {
      if (w === null) {
        localStorage.removeItem(keyOf(c));
        setWidth(null);
        return;
      }
      const held = Math.round(Math.min(c.max, Math.max(c.min, w)));
      localStorage.setItem(keyOf(c), String(held));
      setWidth(held);
    },
    // A column's bounds do not change while it is shown.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [c.name],
  );
  return [width, set];
}

/** The style that gives a column its width: the one kept, never more than
 *  60% of the page (a narrow window leaves room for the rest); none kept:
 *  its own classes size it. */
export const widthStyle = (w: number | null): CSSProperties | undefined => (w === null ? undefined : { width: w, maxWidth: "60vw" });

/** The border between a column and the rest, to drag. `side`: where the
 *  column is (its border on its right, or on its left). */
export function Divider({ column, side, width, set, label }: { column: Column; side: "left" | "right"; width: number | null; set: (w: number | null) => void; label: string }) {
  const [dragging, setDragging] = useState(false);
  // Dragging right widens a column on the left, narrows one on the right.
  const dir = side === "left" ? 1 : -1;
  // Its column's width as drawn (its classes may size it by the window),
  // for what the separator says it is.
  const self = useRef<HTMLDivElement>(null);
  const [drawn, setDrawn] = useState<number | null>(null);
  useLayoutEffect(() => {
    const col = (side === "left" ? self.current?.previousElementSibling : self.current?.nextElementSibling) as HTMLElement | null | undefined;
    if (!col) return;
    const ro = new ResizeObserver(() => setDrawn(Math.round(col.getBoundingClientRect().width)));
    ro.observe(col);
    return () => ro.disconnect();
  }, [side]);
  const now = (el: HTMLElement) => {
    const col = (side === "left" ? el.previousElementSibling : el.nextElementSibling) as HTMLElement | null;
    return col?.getBoundingClientRect().width ?? width ?? column.width;
  };
  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const el = e.currentTarget;
    const from = now(el);
    const x0 = e.clientX;
    el.setPointerCapture(e.pointerId);
    setDragging(true);
    document.documentElement.classList.add("dragging-column");
    const move = (m: globalThis.PointerEvent) => set(from + dir * (m.clientX - x0));
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
      setDragging(false);
      document.documentElement.classList.remove("dragging-column");
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = (e.shiftKey ? 4 : 1) * STEP;
    const w = now(e.currentTarget);
    if (e.key === "ArrowRight") set(w + dir * step);
    else if (e.key === "ArrowLeft") set(w - dir * step);
    else if (e.key === "Home") set(column.min);
    else if (e.key === "End") set(column.max);
    else if (e.key === "Enter") set(null);
    else return;
    e.preventDefault();
  };
  const shown = drawn ?? Math.round(width ?? column.width);
  return (
    <div
      ref={self}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={shown}
      aria-valuemin={column.min}
      aria-valuemax={column.max}
      title={t("Drag to resize · double-click: back to its own width", "拖动调整宽度 · 双击恢复默认宽度")}
      tabIndex={0}
      data-divider={column.name}
      data-dragging={dragging || undefined}
      onPointerDown={onPointerDown}
      onKeyDown={onKeyDown}
      onDoubleClick={() => set(null)}
      className="group relative z-10 -mx-[3px] w-[7px] shrink-0 cursor-col-resize touch-none outline-none select-none"
    >
      <span
        aria-hidden
        className="absolute inset-y-0 left-[3px] w-px bg-transparent transition-colors group-hover:bg-accent group-focus-visible:bg-accent group-data-[dragging]:bg-accent"
      />
    </div>
  );
}
