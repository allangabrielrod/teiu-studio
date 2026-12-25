/** Column widths the user changes, shared by the results grid and the table editor. */
import { useEffect, useRef, useState, type HTMLAttributes, type KeyboardEvent, type MouseEvent } from "react";
import { create } from "zustand";
import { useT } from "../../app/store";

export const MIN_WIDTH = 56;
/** What one press of Left or Right adds or takes. */
const STEP = 16;

// Kept outside the grids, which are mounted again by a new run.
export const useColumnWidths = create<Record<string, number[]>>(() => ({}));

interface Resize {
  /** Names the columns shown: the same columns keep their widths. */
  id: string;
  /** The widths on screen, read before the first change. */
  current(): number[];
  /** The width that shows all of a column. `header` is its header cell. */
  fit(column: number, header: HTMLElement): number;
}

export function useColumnResize({ id, current, fit }: Resize) {
  const t = useT();
  const widths = useColumnWidths((s) => s[id]);
  const [dragged, setDragged] = useState<number | null>(null);
  /** A drag or a double click on an edge is not a click on the header. */
  const onEdge = useRef(false);
  const stop = useRef<() => void>(undefined);
  useEffect(() => () => stop.current?.(), []);

  const now = () => useColumnWidths.getState()[id] ?? current();
  const resize = (column: number, width: number) =>
    useColumnWidths.setState({ [id]: now().map((w, i) => (i === column ? Math.max(MIN_WIDTH, Math.round(width)) : w)) });

  const drag = (column: number) => (e: MouseEvent) => {
    if (e.button !== 0) return;
    // No text selection while dragging.
    e.preventDefault();
    stop.current?.();
    onEdge.current = true;
    const from = e.clientX;
    const start = now()[column];
    const move = (event: globalThis.MouseEvent) => {
      // A press that does not move leaves the widths as they are.
      if (event.clientX !== from || useColumnWidths.getState()[id]) resize(column, start + event.clientX - from);
    };
    const release = () => {
      stop.current?.();
      // The click of this press comes right after the release.
      setTimeout(() => (onEdge.current = false));
    };
    stop.current = () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", release);
      document.documentElement.classList.remove("rz-cursor");
      setDragged(null);
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", release);
    document.documentElement.classList.add("rz-cursor");
    setDragged(column);
  };

  const edge = (column: number, side: "l" | "r") => (
    <span
      className={`rz rz-${side}`}
      aria-hidden
      onMouseDown={drag(column)}
      onDoubleClick={(e) => {
        e.stopPropagation();
        // The left edge of a header is the right edge of the one before it.
        const header = e.currentTarget.parentElement!;
        resize(column, fit(column, (side === "l" ? header.previousElementSibling : header) as HTMLElement));
      }}
    />
  );

  /** Adds resizing to the props of a header. `edges` goes last among its children. */
  const header = <E extends HTMLElement>(column: number, props: HTMLAttributes<E> = {}) => ({
    ...props,
    tabIndex: 0,
    title: [props.title, t("Drag the right edge to resize. Double-click it to fit the content.")].filter(Boolean).join("\n"),
    className: `${props.className ?? ""} ${dragged === column ? "rz-hot" : ""}`,
    onClickCapture: (e: MouseEvent<E>) => {
      if (onEdge.current) e.stopPropagation();
    },
    onKeyDown: (e: KeyboardEvent<E>) => {
      const step = e.key === "ArrowRight" ? STEP : e.key === "ArrowLeft" ? -STEP : 0;
      if ((!step && e.key !== "Enter") || e.shiftKey || e.altKey || e.metaKey || e.ctrlKey) return props.onKeyDown?.(e);
      // The arrows of the grid move the selection instead.
      e.preventDefault();
      e.stopPropagation();
      resize(column, step ? now()[column] + step : fit(column, e.currentTarget));
    },
  });
  const edges = (column: number) => (
    <>
      {column > 0 && edge(column - 1, "l")}
      {edge(column, "r")}
    </>
  );

  return { widths, header, edges };
}
