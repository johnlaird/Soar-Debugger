import { useCallback, useState } from "react";

/** The Run layout's pane sizes, in pixels. */
export interface PaneSizes {
  left: number;
  right: number;
  bottom: number;
}

export const PANE_DEFAULT: PaneSizes = { left: 240, right: 380, bottom: 250 };
const KEY = "soar-debugger.paneSizes";
const MIN = 120;

function load(): PaneSizes {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? "null") as Partial<PaneSizes> | null;
    return { ...PANE_DEFAULT, ...saved };
  } catch {
    return PANE_DEFAULT;
  }
}

/** The pane sizes, kept between sessions, and a setter that clamps them. */
export function usePaneSizes(): [PaneSizes, (s: PaneSizes) => void, () => void] {
  const [sizes, setSizes] = useState(load);
  const set = useCallback((s: PaneSizes) => {
    setSizes(s);
    localStorage.setItem(KEY, JSON.stringify(s));
  }, []);
  const reset = useCallback(() => {
    setSizes(PANE_DEFAULT);
    localStorage.removeItem(KEY);
  }, []);
  return [sizes, set, reset];
}

interface Props {
  /** Which edge it moves: the left pane's, the right pane's, or the bottom pane's. */
  edge: keyof PaneSizes;
  sizes: PaneSizes;
  onResize: (s: PaneSizes) => void;
  /** Double-click puts the default sizes back. */
  onReset: () => void;
}

/**
 * A bar between panes that can be dragged to resize them. It sits in the
 * gap between grid cells; dragging changes one size, and the center pane
 * takes up the rest.
 */
export function Splitter({ edge, sizes, onResize, onReset }: Props) {
  const vertical = edge !== "bottom";
  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    const bar = e.currentTarget;
    bar.setPointerCapture(e.pointerId);
    const start = vertical ? e.clientX : e.clientY;
    const from = sizes[edge];
    // The center pane keeps at least this much room.
    const room = vertical ? window.innerWidth - sizes.left - sizes.right - 2 * MIN : window.innerHeight - 260;
    const max = from + Math.max(0, room);
    const move = (m: PointerEvent) => {
      const delta = (vertical ? m.clientX : m.clientY) - start;
      // Dragging the left bar right widens the left pane; the others shrink theirs.
      const size = edge === "left" ? from + delta : from - delta;
      onResize({ ...sizes, [edge]: Math.round(Math.min(max, Math.max(MIN, size))) });
    };
    const up = () => {
      bar.removeEventListener("pointermove", move);
      bar.removeEventListener("pointerup", up);
      bar.removeEventListener("pointercancel", up);
    };
    bar.addEventListener("pointermove", move);
    bar.addEventListener("pointerup", up);
    bar.addEventListener("pointercancel", up);
  };
  const onKeyDown = (e: React.KeyboardEvent) => {
    const step = e.shiftKey ? 50 : 10;
    const grow = edge === "left" ? "ArrowRight" : edge === "right" ? "ArrowLeft" : "ArrowUp";
    const shrink = edge === "left" ? "ArrowLeft" : edge === "right" ? "ArrowRight" : "ArrowDown";
    if (e.key !== grow && e.key !== shrink) return;
    e.preventDefault();
    const size = sizes[edge] + (e.key === grow ? step : -step);
    onResize({ ...sizes, [edge]: Math.max(MIN, size) });
  };
  return (
    <div
      className={`splitter splitter-${edge}`}
      role="separator"
      aria-orientation={vertical ? "vertical" : "horizontal"}
      aria-label={`Resize the ${edge === "bottom" ? "timeline" : edge} pane`}
      aria-valuenow={sizes[edge]}
      tabIndex={0}
      title="Drag to resize; double-click for the default sizes"
      onPointerDown={onPointerDown}
      onKeyDown={onKeyDown}
      onDoubleClick={onReset}
    />
  );
}
