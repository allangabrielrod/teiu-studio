import type { Cell } from "../../ipc";

const CHARACTER = 7.8;
const PADDING = 26;

/** Pixel widths from the header and a sample of rows, for the monospaced grid. */
export function columnWidths(columns: string[], rows: Cell[][]): number[] {
  const sample = rows.slice(0, 100);
  return columns.map((name, i) => {
    const longest = sample.reduce((max, row) => Math.max(max, row[i]?.length ?? 4), name.length);
    return Math.round(Math.min(420, Math.max(70, longest * CHARACTER + PADDING)));
  });
}
