/** Loaded rows and pending edits of each table that was opened. */
import { create } from "zustand";
import { api, toDbError, type Change, type DbError, type TableData, type TableRef } from "../../ipc";
import * as edit from "./changes";

export const TABLE_ROW_LIMIT = 1000;

export interface OpenTable extends TableRef {
  connectionId: string;
}

export type TableView = "data" | "structure" | "diagram";

export interface TableState extends edit.Pending {
  view: TableView;
  data: TableData | null;
  loading: boolean;
  loadError: DbError | null;
  /** The filter of the last load. */
  filter: string;
  /** The SQL under review, with the changes it was written from. */
  review: { statements: string[]; changes: Change[] } | null;
  applying: boolean;
  applyError: DbError | null;
}

export const emptyTable: TableState = {
  ...edit.noChanges,
  view: "data",
  data: null,
  loading: false,
  loadError: null,
  filter: "",
  review: null,
  applying: false,
  applyError: null,
};

export const tableKey = (table: OpenTable) =>
  JSON.stringify([table.connectionId, table.database, table.schema, table.name]);

export const tableRef = ({ database, schema, name }: OpenTable): TableRef => ({ database, schema, name });

interface Tables {
  tables: Record<string, TableState>;
  setView(table: OpenTable, view: TableView): void;
  load(table: OpenTable, filter?: string): Promise<void>;
  /** Changes the pending edits. It closes the review, whose SQL would be stale. */
  change(table: OpenTable, edit: (pending: edit.Pending) => edit.Pending): void;
  addRow(table: OpenTable): void;
  openReview(table: OpenTable): Promise<void>;
  closeReview(table: OpenTable): void;
  apply(table: OpenTable): Promise<void>;
  /** Drops everything about a connection, pending edits included. */
  forget(connectionId: string): void;
}

let rowSeq = 0;
const loads: Record<string, number> = {};

export const useTables = create<Tables>()((set, get) => {
  const read = (table: OpenTable) => get().tables[tableKey(table)] ?? emptyTable;
  const patch = (table: OpenTable, change: Partial<TableState>) =>
    set((s) => ({ tables: { ...s.tables, [tableKey(table)]: { ...read(table), ...change } } }));

  return {
    tables: {},
    setView: (table, view) => patch(table, { view }),

    async load(table, filter = read(table).filter) {
      const number = (loads[tableKey(table)] = (loads[tableKey(table)] ?? 0) + 1);
      patch(table, { loading: true, loadError: null, filter });
      try {
        const data = await api.tableRows(table.connectionId, tableRef(table), filter, TABLE_ROW_LIMIT);
        if (loads[tableKey(table)] === number) patch(table, { data, loading: false });
      } catch (error) {
        if (loads[tableKey(table)] === number) patch(table, { loading: false, loadError: toDbError(error) });
      }
    },
    change(table, apply) {
      const state = read(table);
      if (state.applying) return;
      patch(table, { ...apply({ changed: state.changed, added: state.added }), review: null, applyError: null });
    },
    addRow(table) {
      const id = ++rowSeq;
      get().change(table, (pending) => edit.addRow(pending, id));
    },
    async openReview(table) {
      const { changed, added } = read(table);
      const changes = edit.toChanges({ changed, added });
      try {
        const statements = await api.previewChanges(table.connectionId, tableRef(table), changes);
        // Edited meanwhile: this SQL no longer says what is pending.
        if (read(table).changed !== changed || read(table).added !== added) return;
        patch(table, { review: { statements, changes }, applyError: null });
      } catch (error) {
        patch(table, { applyError: toDbError(error) });
      }
    },
    closeReview: (table) => patch(table, { review: null, applyError: null }),
    async apply(table) {
      const { review, applying } = read(table);
      if (!review || applying) return;
      patch(table, { applying: true, applyError: null });
      try {
        await api.applyChanges(table.connectionId, tableRef(table), review.changes);
      } catch (error) {
        const failure = toDbError(error);
        // Without a transaction, some changes may be in: they are not to be sent again.
        if (failure.partial) {
          const { changed, added } = read(table);
          patch(table, { ...edit.dropApplied({ changed, added }, Number(failure.detailArgs?.[0] ?? 0)), applying: false, review: null, applyError: failure });
          await get().load(table);
          return;
        }
        patch(table, { applying: false, applyError: failure });
        return;
      }
      patch(table, { ...edit.noChanges, applying: false, review: null });
      await get().load(table);
    },
    forget(connectionId) {
      set((s) => ({
        tables: Object.fromEntries(Object.entries(s.tables).filter(([key]) => JSON.parse(key)[0] !== connectionId)),
      }));
    },
  };
});
