import { useEffect, useMemo, useState } from "react";
import { engineOf } from "../../app/engines";
import { useActive, useApp, useT } from "../../app/store";
import type { Cell, Column } from "../../ipc";
import { walker } from "../../theme";
import { useCellSelection } from "../results/useCellSelection";
import { CellView } from "./CellView";
import { countChanges, removeAdded, setAddedValue, setValue, toggleDelete, visibleRows } from "./changes";
import { ReviewPanel } from "./ReviewPanel";
import { TableBanner } from "./TableBanner";
import { emptyTable, tableKey, useTables } from "./store";
import type { ViewProps } from "./TableScreen";
import { Art } from "../../theme/Art";
import { errorDetail, errorMessage } from "../../app/errors";

export function DataView({ table, tabs }: ViewProps) {
  const t = useT();
  const active = useActive();
  const theme = useApp((s) => s.theme);
  const state = useTables((s) => s.tables[tableKey(table)]) ?? emptyTable;
  const { load, change, addRow, openReview } = useTables();
  const [filter, setFilter] = useState(state.filter);
  const key = tableKey(table);

  useEffect(() => {
    setFilter(useTables.getState().tables[key]?.filter ?? "");
    void useTables.getState().load(table);
    // The key names the table; the object may be a new one for the same table.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  const { data, loading, loadError, changed, added, review } = state;
  const keyless = !!data && data.primaryKey.length === 0;
  const editable = !!data && !keyless && !active?.readOnly;
  const count = countChanges(state);

  const rows = data ? visibleRows(data, state) : [];

  // Rows are selected by position: other rows, or another order of them, drop the selection.
  const rowIds = JSON.stringify([rows.map((row) => row.id), added.map((row) => row.id)]);
  const shownRows = useMemo(() => ({}), [data, rowIds]);
  const names = data?.columns.map((column) => column.name) ?? [];
  const selection = useCellSelection({
    names,
    rowCount: rows.length + added.length,
    // What the grid shows: a pending value rather than the one it replaces.
    valueAt: (r, c) => {
      if (r >= rows.length) return added[r - rows.length].values[names[c]];
      const pending = changed[rows[r].id];
      if (pending && !pending.deleted && names[c] in pending.values) return pending.values[names[c]];
      return { ...rows[r].original, ...pending?.original }[names[c]];
    },
    isClipped: (r, c) => r < rows.length && rows[r].clipped.has(names[c]),
    rows: shownRows,
  });

  const cassandra = engineOf(active).id === "cassandra";
  const canWrite = (column: Column) => editable && !column.generated;
  // A Cassandra key names the row: it cannot be changed, only written for a new one.
  const canChange = (column: Column) => canWrite(column) && !(cassandra && data!.primaryKey.includes(column.name));

  return (
    <>
      <div className="bar wrap">
        {tabs}
        <form
          className="sp"
          onSubmit={(e) => {
            e.preventDefault();
            void load(table, filter);
          }}
        >
          <input aria-label={t("Filter rows")} placeholder={cassandra ? t("Filter: a CQL condition") : t("Filter: status = 'paid'")} className="mono filter" value={filter} onChange={(e) => setFilter(e.target.value)} />
        </form>
        <button className="btn" disabled={!editable} onClick={() => addRow(table)}>{t("Add row")}</button>
        {count > 0 && (
          <button className="btn pri" onClick={() => void openReview(table)}>
            {count === 1 ? t("Review 1 change") : t("Review {0} changes", count)}
          </button>
        )}
      </div>
      <TableBanner connectionId={table.connectionId} />
      {keyless && <div className="note-line">{t("This table has no primary key, so its rows cannot be edited.")}</div>}
      {loadError && (
        <div className="note-line">
          <div className="err" role="alert">
            <span className="mono">{errorMessage(t, loadError)}</span>
            {loadError.hint && <div>{t(loadError.hint)}</div>}
          </div>
        </div>
      )}
      {!data ? (
        <div className="state" role="status">
          {loading && <Art className="wait" svg={walker(theme)} height={56} />}
        </div>
      ) : (
        <div className="data grid" aria-busy={loading} {...selection.containerProps}>
          <table>
            <thead>
              <tr>
                <th>{t("change")}</th>
                {data.columns.map((column, c) => <th key={column.name} title={column.dataType} {...selection.headerProps(c)}>{column.name}</th>)}
              </tr>
            </thead>
            <tbody>
              {rows.map((row, r) => {
                const pending = changed[row.id];
                const deleted = !!pending?.deleted;
                return (
                  <tr key={row.id}>
                    <td {...selection.rowHeaderProps(r)}>
                      {deleted ? <span className="chip bad">{t("deleted")}</span> : pending && <span className="chip on">{t("edited")}</span>}
                      {editable && row.key && (
                        <button className="row-act" title={t(deleted ? "Keep row" : "Delete row")} aria-label={t(deleted ? "Keep row" : "Delete row")} onClick={() => change(table, (p) => toggleDelete(p, row))}>
                          {deleted ? "↺" : "×"}
                        </button>
                      )}
                    </td>
                    {data.columns.map((column, c) => {
                      const edited = !deleted && !!pending && column.name in pending.values;
                      // A column added after the first edit is not in the pending snapshot.
                      const original: Cell = { ...row.original, ...pending?.original }[column.name];
                      return (
                        <CellView
                          key={column.name}
                          label={column.name}
                          select={selection.cellProps(r, c)}
                          value={edited ? pending.values[column.name] : original}
                          old={edited ? original : undefined}
                          deleted={deleted}
                          onChange={canChange(column) && row.key && !deleted && !row.clipped.has(column.name) ? (value) => change(table, (p) => setValue(p, row, column.name, value)) : undefined}
                        />
                      );
                    })}
                  </tr>
                );
              })}
              {added.map((row, n) => (
                <tr key={`new ${row.id}`}>
                  <td {...selection.rowHeaderProps(rows.length + n)}>
                    <span className="chip">{t("new")}</span>
                    <button className="row-act" title={t("Delete row")} aria-label={t("Delete row")} onClick={() => change(table, (p) => removeAdded(p, row.id))}>×</button>
                  </td>
                  {data.columns.map((column, c) => (
                    <CellView
                      key={column.name}
                      label={column.name}
                      select={selection.cellProps(rows.length + n, c)}
                      value={column.name in row.values ? row.values[column.name] : undefined}
                      onChange={canWrite(column) ? (value) => change(table, (p) => setAddedValue(p, row.id, column.name, value)) : undefined}
                    />
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
          {rows.length === 0 && added.length === 0 && <div className="note-line mu">{t("0 rows")}</div>}
        </div>
      )}
      {data?.truncated && <div className="note-line mu">{t("showing the first {0}", data.rows.length)}</div>}
      {data && selection.overlay}
      {review && <ReviewPanel table={table} />}
      {!review && state.applyError && (
        <div className="note-line">
          <div className="err" role="alert">
            {state.applyError.partial && <b>{t("Some changes were applied and stay. The others are kept.")}</b>}
            <div>{errorMessage(t, state.applyError)}</div>
            {state.applyError.partial && <div>{errorDetail(t, state.applyError)}</div>}
            {state.applyError.hint && <div>{t(state.applyError.hint)}</div>}
          </div>
        </div>
      )}
    </>
  );
}
