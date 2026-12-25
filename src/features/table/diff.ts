/** The pending edits of a table as a line diff, one file per row. */
import type { Cell, TableData } from "../../ipc";
import { rowsOf, type ChangedRow, type Pending, type Row } from "./changes";

interface Text {
  text: string;
  /** The value arrived cut: the line does not hold all of it. */
  cut?: boolean;
}

export interface Side extends Text {
  no: number;
  /** The text before, at and after what differs from the line beside it. */
  parts: [string, string, string];
}

/** An old line beside a new one. An unchanged line has both, alike. */
export interface Pair {
  old?: Side;
  new?: Side;
  changed: boolean;
}

export interface FileDiff {
  id: string;
  kind: "added" | "modified" | "deleted";
  /** The key of the row, or nothing for a new row whose key the server gives. */
  key: string;
  pairs: Pair[];
  plus: number;
  minus: number;
}

const NUMERIC = /^((tiny|small|medium|big)?int(eger)?|varint|numeric|decimal|number|float|double|real|(small)?money|counter|binary_float|binary_double)\b[^[]*$/i;
const BOOLEAN = /^(bool(ean)?|bit)\b[^[]*$/i;
const BINARY = /^(bytea|(tiny|medium|long)?blob|(var)?binary|raw|long raw|image|bit)\b[^[]*$/i;
export const JSON_TYPE = /^jsonb?$/i;

/** Whether a value reads the same without quotes, which no `NULL` or text does. */
function bare(value: string, type: string) {
  if (NUMERIC.test(type)) return /^-?\d+(\.\d+)?(e[+-]?\d+)?$/i.test(value);
  if (BOOLEAN.test(type) && /^(true|false|0|1)$/.test(value)) return true;
  return BINARY.test(type) && /^(0x|\\x)?[0-9a-f]+$/i.test(value);
}

/** Indents a JSON document without rewriting any of its tokens: numbers keep every digit. */
function indented(json: string): string | null {
  try {
    JSON.parse(json);
  } catch {
    return null;
  }
  const tokens = json.match(/"(?:[^"\\]|\\.)*"|[{}[\],:]|[^\s{}[\],:"]+/g) ?? [];
  let out = "";
  let depth = 0;
  const line = () => `\n${"  ".repeat(depth)}`;
  tokens.forEach((token, i) => {
    if (token === "{" || token === "[") {
      depth++;
      out += token;
      if (tokens[i + 1] !== "}" && tokens[i + 1] !== "]") out += line();
    } else if (token === "}" || token === "]") {
      depth--;
      if (tokens[i - 1] !== "{" && tokens[i - 1] !== "[") out += line();
      out += token;
    } else if (token === ",") out += token + line();
    else out += token === ":" ? ": " : token;
  });
  return out;
}

/** Characters that cannot be seen, or that reorder the ones around them. */
const HIDDEN = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u200b-\u200f\u2028-\u202e\u2060-\u2069\ufeff]/g;
const visible = (line: string) =>
  line.replace(HIDDEN, (c) => `⟨U+${c.charCodeAt(0).toString(16).toUpperCase().padStart(4, "0")}⟩`);

function columnLines(column: string, value: Cell, type: string, format: boolean, cut: boolean): Text[] {
  const name = visible(column);
  if (value === null) return [{ text: `${name}: NULL` }];
  const json = format ? indented(value) : null;
  const block = json?.includes("\n") ? json : value.includes("\n") ? value : null;
  const lines: Text[] = block === null
    ? [{ text: `${name}: ${visible(bare(value, type) ? value : `'${value.replace(/'/g, "''")}'`)}` }]
    : [{ text: `${name}:` }, ...block.split("\n").map((line) => ({ text: `  ${visible(line)}` }))];
  if (cut) lines[lines.length - 1].cut = true;
  return lines;
}

/** Above this many comparisons, the lines that differ are all removed and added again. */
const LCS_LIMIT = 4_000_000;

type Op = [Text | undefined, Text | undefined];

/** The lines of `before` and `after` in order: kept (both), removed or added. */
function lineOps(before: Text[], after: Text[]): Op[] {
  let head = 0;
  while (head < before.length && head < after.length && before[head].text === after[head].text) head++;
  let tail = 0;
  while (tail < before.length - head && tail < after.length - head && before[before.length - 1 - tail].text === after[after.length - 1 - tail].text) tail++;
  const x = before.slice(head, before.length - tail);
  const y = after.slice(head, after.length - tail);
  const ops: Op[] = before.slice(0, head).map((line, i) => [line, after[i]]);
  let i = 0;
  let j = 0;
  if (x.length * y.length <= LCS_LIMIT) {
    const length = Array.from({ length: x.length + 1 }, () => new Int32Array(y.length + 1));
    for (let a = x.length - 1; a >= 0; a--)
      for (let b = y.length - 1; b >= 0; b--)
        length[a][b] = x[a].text === y[b].text ? length[a + 1][b + 1] + 1 : Math.max(length[a + 1][b], length[a][b + 1]);
    while (i < x.length && j < y.length) {
      if (x[i].text === y[j].text) ops.push([x[i++], y[j++]]);
      else if (length[i + 1][j] >= length[i][j + 1]) ops.push([x[i++], undefined]);
      else ops.push([undefined, y[j++]]);
    }
  }
  while (i < x.length) ops.push([x[i++], undefined]);
  while (j < y.length) ops.push([undefined, y[j++]]);
  return [...ops, ...before.slice(before.length - tail).map((line, k): Op => [line, after[after.length - tail + k]])];
}

/** Splits two lines around what differs between them, by whole characters. */
function mark(old: Side, next: Side) {
  const a = Array.from(old.text);
  const b = Array.from(next.text);
  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;
  let tail = 0;
  while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
  const split = (c: string[]): Side["parts"] => [c.slice(0, head).join(""), c.slice(head, c.length - tail).join(""), c.slice(c.length - tail).join("")];
  old.parts = split(a);
  next.parts = split(b);
}

/** Numbers the lines of each side and pairs each removed line with the one that replaces it. */
function pairUp(columns: Op[][]): Pair[] {
  const numbers = [0, 0];
  const side = (line: Text | undefined, which: 0 | 1): Side | undefined =>
    line && { ...line, no: ++numbers[which], parts: [line.text, "", ""] };
  const pairs: Pair[] = [];
  for (const ops of columns) {
    let removed: Side[] = [];
    let added: Side[] = [];
    const flush = () => {
      for (let i = 0; i < Math.max(removed.length, added.length); i++) {
        if (removed[i] && added[i]) mark(removed[i], added[i]);
        pairs.push({ old: removed[i], new: added[i], changed: true });
      }
      removed = [];
      added = [];
    };
    for (const [before, after] of ops) {
      if (before && after) {
        flush();
        pairs.push({ old: side(before, 0), new: side(after, 1), changed: false });
      } else if (before) removed.push(side(before, 0)!);
      else added.push(side(after, 1)!);
    }
    flush();
  }
  return pairs;
}

const keyName = (columns: string[], values: Record<string, Cell>) =>
  columns.every((column) => values[column] !== undefined)
    ? columns.map((column) => visible(`${column} ${values[column] ?? "NULL"}`)).join(", ")
    : "";

/** One file for each row `toChanges` sends, in the same order. */
export function diffRows(data: TableData, pending: Pending): FileDiff[] {
  const types = new Map(data.columns.map((column) => [column.name, column.dataType]));
  const loaded = new Map<string, Row>(rowsOf(data).map((row) => [row.id, row]));
  // The table's order, then any column only the edits still know of.
  const columnsOf = (...rows: Record<string, Cell>[]) =>
    [...new Set([...types.keys(), ...rows.flatMap(Object.keys)])].filter((column) => rows.some((row) => column in row));

  const file = (id: string, kind: FileDiff["kind"], key: string, columns: Op[][]): FileDiff => {
    const pairs = pairUp(columns);
    return {
      id,
      kind,
      key,
      pairs,
      plus: pairs.filter((pair) => pair.changed && pair.new).length,
      minus: pairs.filter((pair) => pair.changed && pair.old).length,
    };
  };

  const changed = ([id, row]: [string, ChangedRow]) => {
    // A column added after the first edit is not in the pending snapshot.
    const original = { ...loaded.get(id)?.original, ...row.original };
    const after = row.deleted ? {} : { ...original, ...row.values };
    const columns = columnsOf(original, after).map((column) => {
      const type = types.get(column) ?? "";
      const cut = row.clipped.includes(column);
      const edited = !row.deleted && column in row.values;
      const old = column in original ? original[column] : undefined;
      const next = edited ? row.values[column] : old;
      const lines = (format: boolean) => [
        old === undefined ? [] : columnLines(column, old, type, format, cut),
        row.deleted || next === undefined ? [] : columnLines(column, next, type, format, cut && !edited),
      ];
      let [x, y] = lines(JSON_TYPE.test(type));
      // Indenting must not make a change of spacing look like no change.
      if (edited && x.map((l) => l.text).join("\n") === y.map((l) => l.text).join("\n")) [x, y] = lines(false);
      return lineOps(x, y);
    });
    return file(id, row.deleted ? "deleted" : "modified", keyName(row.key.map((k) => k.column), original), columns);
  };

  return [
    ...Object.entries(pending.changed).map(changed),
    ...pending.added.map((row) =>
      file(
        `new ${row.id}`,
        "added",
        data.primaryKey.length ? keyName(data.primaryKey, row.values) : "",
        columnsOf(row.values).map((column) => {
          const type = types.get(column) ?? "";
          return lineOps([], columnLines(column, row.values[column], type, JSON_TYPE.test(type), false));
        }),
      ),
    ),
  ];
}
