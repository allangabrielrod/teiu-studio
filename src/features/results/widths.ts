import type { Cell } from "../../ipc";

const CHARACTER = 7.8;
export const PADDING = 26;
/** A value cut at 10,000 characters must not make a column of that width. */
export const MAX_FIT = 1200;
// East Asian and emoji characters take two columns of the monospaced font.
const WIDE = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\uff00-\uff60\u{1f300}-\u{1faff}\u{20000}-\u{3fffd}]/gu;

/** A narrower font keeps the default, which only leaves some room. */
export const characterWidth = (measured?: number) => Math.max(CHARACTER, measured ? measured + 0.3 : 0);

/**
 * Pixel widths from the header and a sample of rows, for the monospaced grid. `measured` is
 * the width of one character in a font other than the bundled ones.
 */
export function columnWidths(columns: string[], rows: Cell[][], measured?: number): number[] {
  const character = characterWidth(measured);
  const sample = rows.slice(0, 100);
  return columns.map((name, i) => {
    const longest = sample.reduce((max, row) => Math.max(max, row[i]?.length ?? 4), name.length);
    return Math.round(Math.min(420, Math.max(70, longest * character + PADDING)));
  });
}

export const textLength = (line: string) => line.length + (line.match(WIDE)?.length ?? 0);

/** The width that shows every value of a column, off screen included, and its header. */
export function fitWidth(rows: Cell[][], column: number, header: number, measured?: number): number {
  let longest = 0;
  for (const row of rows) {
    // A cell shows one line for each line of its value, the first one in view.
    for (const line of (row[column] ?? "NULL").split("\n")) longest = Math.max(longest, textLength(line));
  }
  return Math.ceil(Math.min(MAX_FIT, Math.max(header, longest * characterWidth(measured) + PADDING)));
}
