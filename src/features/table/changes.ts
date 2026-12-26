/** Pending edits of a table, kept apart from the rows the server sent. */
import type { Cell, Change, ColumnValue, TableData } from "../../ipc";

export interface ChangedRow {
  key: ColumnValue[];
  /** The row as it was when first edited, by column. */
  original: Record<string, Cell>;
  /** Columns whose original arrived cut, so it cannot be compared. */
  clipped: string[];
  values: Record<string, Cell>;
  deleted: boolean;
}

export interface AddedRow {
  id: number;
  /** Only the columns the user typed; the others take the server's default. */
  values: Record<string, Cell>;
}

export interface Pending {
  changed: Record<string, ChangedRow>;
  added: AddedRow[];
}

export interface Row {
  id: string;
  original: Record<string, Cell>;
  /** Columns whose value arrived cut. */
  clipped: Set<string>;
  /** Missing when the row cannot be identified, so it cannot be edited. */
  key: ColumnValue[] | null;
}

export const noChanges: Pending = { changed: {}, added: [] };

// A table may have hundreds of thousands of rows: what is derived from a load is derived once.
const derived = new WeakMap<TableData, { rows: Row[]; byId: Map<string, Row> }>();
const nothingCut = new Set<string>();

function derive(data: TableData) {
  const known = derived.get(data);
  if (known) return known;
  const cut = new Map<number, Set<string>>();
  for (const [r, c] of data.clipped) {
    const columns = cut.get(r) ?? new Set<string>();
    cut.set(r, columns.add(data.columns[c].name));
  }
  const names = data.columns.map((column) => column.name);
  const byId = new Map<string, Row>();
  const rows = data.rows.map((cells, r) => {
    const original: Record<string, Cell> = {};
    for (let c = 0; c < names.length; c++) original[names[c]] = cells[c];
    const clipped = cut.get(r) ?? nothingCut;
    const whole = data.primaryKey.length > 0 && !data.primaryKey.some((name) => clipped.has(name));
    const key = whole ? data.primaryKey.map((name) => ({ column: name, value: original[name] })) : null;
    const row: Row = { id: key ? JSON.stringify(key.map((k) => k.value)) : `row ${r}`, original, clipped, key };
    byId.set(row.id, row);
    return row;
  });
  const result = { rows, byId };
  derived.set(data, result);
  return result;
}

export const rowsOf = (data: TableData): Row[] => derive(data).rows;

export const rowById = (data: TableData, id: string): Row | undefined => derive(data).byId.get(id);

/** The loaded rows, then the changed ones the filter leaves out, so nothing pends unseen. */
export function visibleRows(data: TableData, pending: Pending): Row[] {
  const { rows, byId } = derive(data);
  const others = Object.entries(pending.changed)
    .filter(([id]) => !byId.has(id))
    .map(([id, row]) => ({ id, key: row.key, original: row.original, clipped: new Set(row.clipped) }));
  return others.length ? rows.concat(others) : rows;
}

const entry = (pending: Pending, row: Row): ChangedRow =>
  pending.changed[row.id] ?? { key: row.key!, original: row.original, clipped: [...row.clipped], values: {}, deleted: false };

/** Keeps the entry only while it still changes something. */
function put(pending: Pending, id: string, change: ChangedRow): Pending {
  const { [id]: _, ...others } = pending.changed;
  const empty = !change.deleted && Object.keys(change.values).length === 0;
  return { ...pending, changed: empty ? others : { ...pending.changed, [id]: change } };
}

export function setValue(pending: Pending, row: Row, column: string, value: Cell): Pending {
  if (!row.key) return pending;
  const change = entry(pending, row);
  const { [column]: _, ...values } = change.values;
  if (value !== change.original[column]) values[column] = value;
  return put(pending, row.id, { ...change, values });
}

export function toggleDelete(pending: Pending, row: Row): Pending {
  if (!row.key) return pending;
  const change = entry(pending, row);
  return put(pending, row.id, { ...change, deleted: !change.deleted });
}

export function addRow(pending: Pending, id: number): Pending {
  return { ...pending, added: [...pending.added, { id, values: {} }] };
}

export function setAddedValue(pending: Pending, id: number, column: string, value: Cell): Pending {
  return {
    ...pending,
    added: pending.added.map((row) => (row.id === id ? { ...row, values: { ...row.values, [column]: value } } : row)),
  };
}

export function removeAdded(pending: Pending, id: number): Pending {
  return { ...pending, added: pending.added.filter((row) => row.id !== id) };
}

export const countChanges = (pending: Pending) => Object.keys(pending.changed).length + pending.added.length;

/** What is left to apply once the first `applied` of `toChanges` are in the database. */
export function dropApplied(pending: Pending, applied: number): Pending {
  const changed = Object.entries(pending.changed);
  return {
    changed: Object.fromEntries(changed.slice(applied)),
    added: pending.added.slice(Math.max(0, applied - changed.length)),
  };
}

const columnValues = (values: Record<string, Cell>) =>
  Object.entries(values).map(([column, value]) => ({ column, value }));

/** The loaded values of `columns`, leaving out the ones that arrived cut. */
const loaded = (row: ChangedRow, columns: string[]) =>
  columns.filter((column) => !row.clipped.includes(column)).map((column) => ({ column, value: row.original[column] }));

export function toChanges(pending: Pending): Change[] {
  return [
    ...Object.values(pending.changed).map((row): Change =>
      row.deleted
        ? { kind: "delete", key: row.key, old: loaded(row, Object.keys(row.original)) }
        : { kind: "update", key: row.key, values: columnValues(row.values), old: loaded(row, Object.keys(row.values)) },
    ),
    ...pending.added.map((row): Change => ({ kind: "insert", values: columnValues(row.values) })),
  ];
}
