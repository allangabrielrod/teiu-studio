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

/** Each selected cell once, as `row:column`. */
export function selectedCells(blocks: Block[]): Set<string> {
  const cells = new Set<string>();
  for (const { a, b } of blocks) {
    for (let r = Math.min(a[0], b[0]); r <= Math.max(a[0], b[0]); r++) {
      for (let c = Math.min(a[1], b[1]); c <= Math.max(a[1], b[1]); c++) cells.add(`${r}:${c}`);
    }
  }
  return cells;
}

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
  const cells = selectedCells(blocks);
  const points = [...cells].map((key) => key.split(":").map(Number));
  const rows = [...new Set(points.map((p) => p[0]))].sort((x, y) => x - y);
  const columns = [...new Set(points.map((p) => p[1]))].sort((x, y) => x - y);
  const at = (r: number, c: number) => (cells.has(`${r}:${c}`) ? valueAt(r, c) : undefined);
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
  if (format === "tsv" && cells.size === 1) {
    const value = valueAt(rows[0], columns[0]);
    return value === "" ? '""' : (value ?? "");
  }
  const write = format === "csv" ? csvField : tabField;
  const lines = rows.map((r) => columns.map((c) => at(r, c)));
  return (format === "tsv" ? lines : [head, ...lines])
    .map((line) => line.map(write).join(format === "csv" ? "," : "\t"))
    .join("\n");
}
