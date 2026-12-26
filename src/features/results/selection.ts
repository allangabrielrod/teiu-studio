/** Which cells of a grid are selected, by row and column index, and the text they are copied as. */
import type { Cell } from "../../ipc";

export type Point = [row: number, column: number];

/** A block from where it started to the cell the cursor is on. */
export interface Block {
  a: Point;
  b: Point;
}

/** `headers` is tab-separated text under the column names. */
export type CopyFormat = "tsv" | "headers" | "csv" | "json";

/** `undefined` is a column of a new row left to the server's default. */
export type ValueAt = (row: number, column: number) => Cell | undefined;

const between = (n: number, x: number, y: number) => n >= Math.min(x, y) && n <= Math.max(x, y);

export const isSelected = (blocks: Block[], row: number, column: number) =>
  blocks.some(({ a, b }) => between(row, a[0], b[0]) && between(column, a[1], b[1]));

type Range = [from: number, to: number];

/** The ranges put together, in order, with no overlap. */
function union(ranges: Range[]): Range[] {
  const merged: Range[] = [];
  for (const [from, to] of [...ranges].sort((x, y) => x[0] - y[0])) {
    const last = merged[merged.length - 1];
    if (last && from <= last[1] + 1) last[1] = Math.max(last[1], to);
    else merged.push([from, to]);
  }
  return merged;
}

const span = (x: number, y: number): Range => [Math.min(x, y), Math.max(x, y)];
const size = (ranges: Range[]) => ranges.reduce((sum, [from, to]) => sum + to - from + 1, 0);
const numbers = (ranges: Range[]) => ranges.flatMap(([from, to]) => Array.from({ length: to - from + 1 }, (_, i) => from + i));

/**
 * How many cells the blocks hold, each once. It does not list them: every row of a large
 * table may be selected, and this is counted on each render.
 */
export function countCells(blocks: Block[]): number {
  // Between two of these rows the same blocks cover every row.
  const edges = [...new Set(blocks.flatMap(({ a, b }) => [Math.min(a[0], b[0]), Math.max(a[0], b[0]) + 1]))].sort((x, y) => x - y);
  let count = 0;
  for (let i = 0; i + 1 < edges.length; i++) {
    const columns = blocks.filter(({ a, b }) => between(edges[i], a[0], b[0])).map(({ a, b }) => span(a[1], b[1]));
    count += (edges[i + 1] - edges[i]) * size(union(columns));
  }
  return count;
}

/** The rows and columns that hold a selected cell, in order. */
export const selectedLines = (blocks: Block[]) => ({
  rows: numbers(union(blocks.map(({ a, b }) => span(a[0], b[0])))),
  columns: numbers(union(blocks.map(({ a, b }) => span(a[1], b[1])))),
});

/** NULL is an empty field and empty text is `""`, as in the CSV export. */
function field(value: Cell | undefined, quoted: (text: string) => boolean): string {
  if (value === null || value === undefined) return "";
  return value === "" || quoted(value) ? `"${value.replace(/"/g, '""')}"` : value;
}

const tabField = (value: Cell | undefined) => field(value, (text) => /[\t\r\n]/.test(text) || text.startsWith('"'));

/** A leading `'` keeps a spreadsheet from running text as a formula, as the export does. */
function csvField(value: Cell | undefined): string {
  const formula = !!value && /^[=+\-@\t\r\n＝＋－＠]/.test(value) && !/^[+-]?(\d+(\.\d*)?|\.\d+)(e[+-]?\d+)?$/i.test(value);
  return field(formula ? `'${value}` : value, (text) => /[,"\r\n]/.test(text));
}

/** Repeated column names would overwrite each other in a JSON object. */
function uniqueNames(names: string[]): string[] {
  const unique: string[] = [];
  for (const name of names) {
    let candidate = name;
    for (let n = 2; unique.includes(candidate) || (n > 2 && names.includes(candidate)); n++) candidate = `${name}_${n}`;
    unique.push(candidate);
  }
  return unique;
}

/**
 * The rows and columns that hold a selected cell. A cell between them that is not selected is
 * an empty field, and is left out of JSON.
 */
export function copyText(format: CopyFormat, blocks: Block[], names: string[], valueAt: ValueAt): string {
  const { rows, columns } = selectedLines(blocks);
  const at = (r: number, c: number) => (isSelected(blocks, r, c) ? valueAt(r, c) : undefined);
  const head = columns.map((c) => names[c]);

  if (format === "json") {
    const keys = uniqueNames(head);
    // Written by hand: an object would move columns named like numbers to the front.
    const objects = rows.map((r) => {
      const entries = columns.flatMap((c, i) => {
        const value = at(r, c);
        return value === undefined ? [] : [`    ${JSON.stringify(keys[i])}: ${JSON.stringify(value)}`];
      });
      return entries.length ? `  {\n${entries.join(",\n")}\n  }` : "  {}";
    });
    return `[\n${objects.join(",\n")}\n]`;
  }
  // One value is pasted as it is, not as a field of a table.
  if (format === "tsv" && countCells(blocks) === 1) {
    const value = valueAt(rows[0], columns[0]);
    return value === "" ? '""' : (value ?? "");
  }
  const write = format === "csv" ? csvField : tabField;
  const lines = rows.map((r) => columns.map((c) => at(r, c)));
  return (format === "tsv" ? lines : [head, ...lines])
    .map((line) => line.map(write).join(format === "csv" ? "," : "\t"))
    .join("\n");
}
