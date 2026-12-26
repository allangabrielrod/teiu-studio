/** Cell selection and copy, shared by the results grid and the table editor. */
import { useEffect, useRef, useState, type ClipboardEvent, type KeyboardEvent, type MouseEvent } from "react";
import { isMac, keyLabel } from "../../app/shortcuts";
import { useT } from "../../app/store";
import { copyText, countCells, isSelected, selectedLines, type Block, type CopyFormat, type Point, type ValueAt } from "./selection";

interface Grid {
  names: string[];
  rowCount: number;
  valueAt: ValueAt;
  /** The value arrived cut, so what is copied is not all of it. */
  isClipped(row: number, column: number): boolean;
  /** A new object when the rows are others, which drops the selection. */
  rows: unknown;
  /** Brings a cell into view. Without it, the cell is in the document and scrolls itself. */
  reveal?(row: number, column: number): void;
  /** Puts a row that is off screen in the document, when only the rows in view are. */
  mount?(row: number): void;
}

const NOTE_MS = 1800;
const CUT_NOTE_MS = 5000;
const moves: Record<string, Point> = { ArrowUp: [-1, 0], ArrowDown: [1, 0], ArrowLeft: [0, -1], ArrowRight: [0, 1] };

// The button of a JSON value is part of its cell: pressing it selects, and dragging starts there.
const typing = (target: EventTarget) => !!(target as Element).closest("input, select, textarea, button:not(.jcell)");
const clamp = (n: number, count: number) => Math.max(0, Math.min(count - 1, n));

export function useCellSelection({ names, rowCount, valueAt, isClipped, rows, reveal, mount }: Grid) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const [state, setState] = useState<{ rows: unknown; blocks: Block[] }>({ rows, blocks: [] });
  const blocks = state.rows === rows ? state.blocks : [];
  const select = (next: Block[]) => setState({ rows, blocks: next });
  const [menu, setMenu] = useState<{ x: number; y: number; row: number; column: number } | null>(null);
  const [note, setNote] = useState("");
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const dragging = useRef(false);

  const columnCount = names.length;
  const count = countCells(blocks);
  const cursor = blocks[blocks.length - 1]?.b;
  const selected = count > 0;

  const rowBlock = (row: number): Block => ({ a: [row, 0], b: [row, columnCount - 1] });
  // The cursor stays at the top, where the column was clicked.
  const columnBlock = (column: number): Block => ({ a: [rowCount - 1, column], b: [0, column] });
  const add = (block: Block, keep: boolean) => {
    setNote("");
    select(keep ? [...blocks, block] : [block]);
  };
  const extend = (to: Point) => {
    setNote("");
    const last = blocks[blocks.length - 1];
    select([...blocks.slice(0, -1), { a: last.a, b: to }]);
  };
  const withKeep = (e: { metaKey: boolean; ctrlKey: boolean }) => (isMac ? e.metaKey : e.ctrlKey);

  const clear = () => {
    setMenu(null);
    setNote("");
    select([]);
  };

  useEffect(() => () => clearTimeout(timer.current), []);
  useEffect(() => {
    const release = () => (dragging.current = false);
    window.addEventListener("mouseup", release);
    return () => window.removeEventListener("mouseup", release);
  }, []);
  useEffect(() => {
    if (!selected && !menu) return;
    const outside = (e: Event) => {
      const target = e.target as Element;
      if (target.closest(".selmenu, .selbar")) return;
      setMenu(null);
      if (!ref.current?.contains(target)) clear();
    };
    window.addEventListener("mousedown", outside);
    return () => window.removeEventListener("mousedown", outside);
  });

  const say = (text: string, ms = NOTE_MS) => {
    setNote(text);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setNote(""), ms);
  };
  const copied = () => {
    const lines = selectedLines(blocks);
    let cut = 0;
    for (const r of lines.rows) {
      for (const c of lines.columns) if (isSelected(blocks, r, c) && isClipped(r, c)) cut++;
    }
    const done = count === 1 ? t("Copied 1 cell") : t("Copied {0} cells", count);
    if (!cut) return say(done);
    say(`${done} · ${cut === 1 ? t("1 value was cut at 10,000 characters") : t("{0} values were cut at 10,000 characters", cut)}`, CUT_NOTE_MS);
  };
  const copy = async (format: CopyFormat) => {
    if (!selected) return;
    try {
      await navigator.clipboard.writeText(copyText(format, blocks, names, valueAt));
      copied();
    } catch {
      say(t("Couldn't copy. Press {0}.", keyLabel("C")));
    }
  };

  const cellAt = (row: number, column: number) => ref.current?.querySelector<HTMLElement>(`[data-cell="${row}:${column}"]`);
  /** An editable cell takes the focus, so Enter edits it; the grid takes it otherwise. */
  const focus = (row: number, column: number) => {
    const cell = cellAt(row, column);
    (cell?.hasAttribute("tabindex") ? cell : ref.current)?.focus({ preventScroll: true });
  };
  const show = (row: number, column: number) => {
    mount?.(row);
    focus(row, column);
    if (reveal) reveal(row, column);
    else cellAt(row, column)?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  };

  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    if (typing(e.target) || !rowCount || !columnCount) return;
    const mod = withKeep(e);
    const key = e.key.toLowerCase();
    if (mod && key === "a") {
      e.preventDefault();
      add({ a: [rowCount - 1, columnCount - 1], b: [0, 0] }, false);
    } else if (mod && key === "c") {
      if (!selected) return;
      e.preventDefault();
      void copy("tsv");
    } else if (e.key === "Escape") {
      if (!selected && !menu) return;
      e.stopPropagation();
      if (menu) setMenu(null);
      else clear();
    } else if (e.key === " " && cursor && (e.shiftKey || mod)) {
      e.preventDefault();
      add(e.shiftKey ? rowBlock(cursor[0]) : columnBlock(cursor[1]), false);
    } else if (moves[e.key]) {
      e.preventDefault();
      // A cell reached with Tab is where the arrows start from.
      const focused = (e.target as Element).getAttribute("data-cell")?.split(":").map(Number) as Point | undefined;
      const from = focused ?? cursor;
      const to: Point = from ? [clamp(from[0] + moves[e.key][0], rowCount), clamp(from[1] + moves[e.key][1], columnCount)] : [0, 0];
      if (e.shiftKey && cursor) extend(to);
      else add({ a: to, b: to }, false);
      show(...to);
    }
  };

  const containerProps = {
    ref,
    tabIndex: 0,
    onKeyDown,
    // The Copy item of the system menu.
    onCopy: (e: ClipboardEvent) => {
      if (!selected || typing(e.target)) return;
      e.preventDefault();
      e.clipboardData.setData("text/plain", copyText("tsv", blocks, names, valueAt));
      copied();
    },
  };

  const cellProps = (row: number, column: number) => ({
    "data-cell": `${row}:${column}`,
    "aria-selected": isSelected(blocks, row, column),
    className: `${isSelected(blocks, row, column) ? "sel" : ""} ${cursor?.[0] === row && cursor[1] === column ? "sel-cur" : ""}`,
    onMouseDown: (e: MouseEvent) => {
      // On macOS Ctrl+click opens the context menu.
      if (e.button !== 0 || (isMac && e.ctrlKey) || typing(e.target)) return;
      // No text selection while dragging.
      e.preventDefault();
      focus(row, column);
      if (e.shiftKey && cursor) extend([row, column]);
      else add({ a: [row, column], b: [row, column] }, withKeep(e));
      dragging.current = true;
    },
    onMouseEnter: (e: MouseEvent) => {
      if (dragging.current && e.buttons & 1 && cursor) extend([row, column]);
    },
    onContextMenu: (e: MouseEvent) => {
      if ((e.target as Element).closest("input")) return;
      e.preventDefault();
      focus(row, column);
      if (!isSelected(blocks, row, column)) add({ a: [row, column], b: [row, column] }, false);
      setMenu({ x: e.clientX, y: e.clientY, row, column });
    },
  });

  /** A cell that is not data, such as the change column, selects its row. */
  const rowHeaderProps = (row: number) => ({
    onMouseDown: (e: MouseEvent) => {
      if (e.button !== 0 || (isMac && e.ctrlKey) || typing(e.target)) return;
      e.preventDefault();
      ref.current?.focus({ preventScroll: true });
      add(rowBlock(row), withKeep(e));
    },
  });

  const selectColumn = (column: number, shift: boolean, keep: boolean) => {
    if (!rowCount) return;
    ref.current?.focus({ preventScroll: true });
    if (shift && cursor) extend([0, column]);
    else add(columnBlock(column), keep);
  };
  const headerProps = (column: number) => ({
    tabIndex: 0,
    className: blocks.some(({ a, b }) => column >= Math.min(a[1], b[1]) && column <= Math.max(a[1], b[1])) ? "sel" : "",
    onMouseDown: (e: MouseEvent) => e.preventDefault(),
    onClick: (e: MouseEvent) => selectColumn(column, e.shiftKey, withKeep(e)),
    onKeyDown: (e: KeyboardEvent) => {
      // Enter fits the column, which the resizing handles.
      if (e.key !== " " || e.shiftKey || withKeep(e)) return;
      e.preventDefault();
      e.stopPropagation();
      selectColumn(column, false, false);
    },
  });

  const run = (action: () => void) => () => {
    setMenu(null);
    ref.current?.focus({ preventScroll: true });
    action();
  };
  const item = (label: string, action: () => void) => (
    <button role="menuitem" onClick={run(action)}>{label}</button>
  );

  const overlay = (
    <>
      {selected && (
        <div className="selbar" role="status" onMouseDown={(e) => e.preventDefault()}>
          <span>{note || (count === 1 ? t("1 cell selected") : t("{0} cells selected", count))}</span>
          <button onClick={() => void copy("tsv")}>{t("Copy")}</button>
        </div>
      )}
      {selected && menu && (
        <div
          className="selmenu"
          role="menu"
          // Kept inside the window.
          ref={(node) => {
            if (!node) return;
            node.style.left = `${Math.max(4, Math.min(menu.x, window.innerWidth - node.offsetWidth - 8))}px`;
            node.style.top = `${Math.max(4, Math.min(menu.y, window.innerHeight - node.offsetHeight - 8))}px`;
            if (!node.contains(document.activeElement)) node.querySelector("button")?.focus();
          }}
          onKeyDown={(e) => {
            if (e.key !== "Escape") return;
            e.stopPropagation();
            setMenu(null);
            ref.current?.focus({ preventScroll: true });
          }}
        >
          {item(t("Copy"), () => void copy("tsv"))}
          {item(t("Copy with headers"), () => void copy("headers"))}
          {item(t("Copy as CSV"), () => void copy("csv"))}
          {item(t("Copy as JSON"), () => void copy("json"))}
          <hr />
          {item(t("Select row"), () => add(rowBlock(menu.row), false))}
          {item(t("Select column"), () => add(columnBlock(menu.column), false))}
        </div>
      )}
    </>
  );

  return { containerProps, cellProps, rowHeaderProps, headerProps, overlay };
}
