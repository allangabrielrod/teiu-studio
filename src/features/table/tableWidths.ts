/**
 * Column widths of the table editor. Only the rows in view are in the document, so they are
 * worked out from the values, and stay the same while scrolling.
 */
import type { Cell, TableData } from "../../ipc";
import { characterWidth, fitWidth, PADDING, textLength } from "../results/widths";
import type { Pending } from "./changes";
import { JSON_TYPE } from "./diff";

const MIN = 80;
/** A long value must not push the other columns out of sight: it can be resized to fit. */
const MAX = 420;
/** The preview of a JSON value is no wider than this, and has a border and padding. */
const JSON_PREVIEW = 230;
const JSON_FRAME = 18;
/** The "edited" chip next to an edited JSON value. */
const CHIP = 70;

const length = (value: Cell | undefined) => (value === undefined ? 1 : value === null ? 4 : textLength(value));
const bound = (width: number) => Math.round(Math.min(MAX, Math.max(MIN, width)));

/** The width of each data column, from its header and every loaded value. */
export function loadedWidths(data: TableData, measured?: number): number[] {
  const character = characterWidth(measured);
  return data.columns.map((column, c) => {
    let longest = 0;
    for (const row of data.rows) longest = Math.max(longest, row[c]?.length ?? 4);
    const json = JSON_TYPE.test(column.dataType);
    // A JSON column says its type in a chip after its name.
    const header = column.name.length * character + PADDING + (json ? column.dataType.length * character + 30 : 0);
    const values = json ? Math.min(JSON_PREVIEW, longest * character + JSON_FRAME) + PADDING : longest * character + PADDING;
    return bound(Math.max(header, values));
  });
}

/** Widens the columns whose pending values need more room, so that an edit stays in view. */
export function pendingWidths(widths: number[], data: TableData, pending: Pending, measured?: number): number[] {
  const character = characterWidth(measured);
  const changed = Object.values(pending.changed);
  if (!changed.length && !pending.added.length) return widths;
  return data.columns.map((column, c) => {
    const json = JSON_TYPE.test(column.dataType);
    const room = (characters: number) => (json ? Math.min(JSON_PREVIEW, characters * character + JSON_FRAME) + CHIP : characters * character) + PADDING;
    let width = widths[c];
    for (const row of changed) {
      if (!(column.name in row.values)) continue;
      // Shown as "new ← old".
      const before = json ? 0 : length(row.original[column.name]) + 3;
      width = Math.max(width, room(length(row.values[column.name]) + before));
    }
    for (const row of pending.added) {
      if (column.name in row.values) width = Math.max(width, room(length(row.values[column.name])));
    }
    return bound(width);
  });
}

/** The width that shows every value of a column, off screen and pending ones included. */
export function fitColumn(data: TableData, pending: Pending, c: number, header: number, measured?: number): number {
  const { name, dataType } = data.columns[c];
  const values = [...Object.values(pending.changed), ...pending.added].flatMap((row) => (name in row.values ? [row.values[name]] : []));
  // A cell shows a value on one line.
  const rows = [...data.rows.map((row) => row[c]), ...values].map((value) => [value?.replace(/\n/g, " ") ?? null]);
  const frame = JSON_TYPE.test(dataType) ? JSON_FRAME : 0;
  return fitWidth(rows, 0, header, measured) + frame;
}
