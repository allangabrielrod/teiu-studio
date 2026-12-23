import { useVirtualizer } from "@tanstack/react-virtual";
import { useMemo, useRef } from "react";
import type { Cell } from "../../ipc";
import { columnWidths } from "./widths";

export function Grid({ columns, rows }: { columns: string[]; rows: Cell[][] }) {
  const scroller = useRef<HTMLDivElement>(null);
  const widths = useMemo(() => columnWidths(columns, rows), [columns, rows]);
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scroller.current, estimateSize: () => 30, overscan: 10 });
  const width = widths.reduce((a, b) => a + b, 0);
  return (
    <div className="grid" ref={scroller} role="grid" aria-rowcount={rows.length + 1}>
      <div className="grid-row grid-head" role="row" style={{ minWidth: width }}>
        {columns.map((name, i) => (
          <div key={i} className="grid-cell" role="columnheader" style={{ width: widths[i] }}>{name}</div>
        ))}
      </div>
      <div style={{ height: virtual.getTotalSize(), position: "relative", minWidth: width }}>
        {virtual.getVirtualItems().map((item) => (
          <div key={item.index} role="row" className={`grid-row ${item.index % 2 ? "even" : ""}`} style={{ position: "absolute", top: 0, left: 0, right: 0, minWidth: width, transform: `translateY(${item.start}px)` }}>
            {rows[item.index].map((cell, i) => (
              <div key={i} role="gridcell" className={`grid-cell ${cell === null ? "null" : ""}`} style={{ width: widths[i] }} title={cell ?? "NULL"}>
                {cell === null ? "NULL" : cell}
              </div>
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}
