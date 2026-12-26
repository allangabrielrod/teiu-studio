import { useVirtualizer } from "@tanstack/react-virtual";
import { useMemo, useRef } from "react";
import type { Cell } from "../../ipc";
import { gridCharacter } from "../settings/font";
import { usePreferences } from "../settings/preferences";
import { useCellSelection } from "./useCellSelection";
import { useColumnResize } from "./useColumnResize";
import { columnWidths, fitWidth } from "./widths";
import { contentWidth } from "./contentWidth";

const ROW = 30;
// What the server side cuts a value at, before adding "…".
const CUT_AT = 10_000;

/** `clipped` says that some value of the result arrived cut. */
export function Grid({ columns, rows, clipped }: { columns: string[]; rows: Cell[][]; clipped?: boolean }) {
  const scroller = useRef<HTMLDivElement>(null);
  const preferences = usePreferences((s) => s.values);
  const character = useMemo(() => gridCharacter(preferences), [preferences]);
  const natural = useMemo(() => columnWidths(columns, rows, character), [columns, rows, character]);
  const resize = useColumnResize({
    id: JSON.stringify(["grid", columns]),
    current: () => natural,
    fit: (column, header) => fitWidth(rows, column, contentWidth(header), character),
  });
  const widths = resize.widths ?? natural;
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scroller.current, estimateSize: () => ROW, overscan: 10 });
  const width = widths.reduce((a, b) => a + b, 0);
  // A cell off screen is not in the document; the header covers the first row of the view.
  const reveal = (row: number, column: number) => {
    const view = scroller.current!;
    const left = widths.slice(0, column).reduce((a, b) => a + b, 0);
    view.scrollTop = Math.max(Math.min(view.scrollTop, row * ROW), (row + 2) * ROW - view.clientHeight);
    view.scrollLeft = Math.max(Math.min(view.scrollLeft, left), left + widths[column] - view.clientWidth);
  };
  const selection = useCellSelection({
    names: columns,
    rowCount: rows.length,
    valueAt: (r, c) => rows[r][c],
    isClipped: (r, c) => !!clipped && (rows[r][c]?.length ?? 0) > CUT_AT && rows[r][c]!.endsWith("…"),
    rows,
    reveal,
  });
  return (
    <>
    <div
      className="grid"
      role="grid"
      aria-rowcount={rows.length + 1}
      aria-multiselectable
      {...selection.containerProps}
      ref={(node) => {
        scroller.current = node;
        selection.containerProps.ref.current = node;
      }}
    >
      <div className="grid-row grid-head" role="row" style={{ minWidth: width }}>
        {columns.map((name, i) => (
          <div key={i} role="columnheader" style={{ width: widths[i] }} {...resize.header(i, { ...selection.headerProps(i), className: `grid-cell ${selection.headerProps(i).className}` })}>
            {name}
            {resize.edges(i)}
          </div>
        ))}
      </div>
      <div style={{ height: virtual.getTotalSize(), position: "relative", minWidth: width }}>
        {virtual.getVirtualItems().map((item) => (
          <div key={item.index} role="row" className={`grid-row ${item.index % 2 ? "even" : ""}`} style={{ position: "absolute", top: 0, left: 0, right: 0, minWidth: width, transform: `translateY(${item.start}px)` }}>
            {rows[item.index].map((cell, i) => (
              <div key={i} role="gridcell" style={{ width: widths[i] }} title={cell ?? "NULL"} {...selection.cellProps(item.index, i)} className={`grid-cell ${cell === null ? "null" : ""} ${selection.cellProps(item.index, i).className}`}>
                {cell === null ? "NULL" : cell}
              </div>
            ))}
          </div>
        ))}
      </div>
    </div>
    {selection.overlay}
    </>
  );
}
