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

export function rowsOf(data: TableData): Row[] {
  const cut = new Set(data.clipped.map(([r, c]) => `${r}:${c}`));
  return data.rows.map((cells, r) => {
    const original = Object.fromEntries(data.columns.map((column, c) => [column.name, cells[c]]));
    const clipped = new Set(data.columns.filter((_, c) => cut.has(`${r}:${c}`)).map((column) => column.name));
    const whole = data.primaryKey.length > 0 && !data.primaryKey.some((name) => clipped.has(name));
    const key = whole ? data.primaryKey.map((name) => ({ column: name, value: original[name] })) : null;
    return { id: key ? JSON.stringify(key.map((k) => k.value)) : `row ${r}`, original, clipped, key };
  });
}

/** The loaded rows, then the changed ones the filter leaves out, so nothing pends unseen. */
export function visibleRows(data: TableData, pending: Pending): Row[] {
  const loaded = rowsOf(data);
  const shown = new Set(loaded.map((row) => row.id));
  const others = Object.entries(pending.changed)
    .filter(([id]) => !shown.has(id))
    .map(([id, row]) => ({ id, key: row.key, original: row.original, clipped: new Set(row.clipped) }));
  return [...loaded, ...others];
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
