import { useEffect, useState } from "react";
import { useActive, useApp, useT } from "../../app/store";
import type { Cell, Column } from "../../ipc";
import { walker } from "../../theme";
import { CellView } from "./CellView";
import { countChanges, removeAdded, setAddedValue, setValue, toggleDelete, visibleRows } from "./changes";
import { ReviewPanel } from "./ReviewPanel";
import { emptyTable, tableKey, useTables } from "./store";
import type { ViewProps } from "./TableScreen";

export function DataView({ table, tabs }: ViewProps) {
  const t = useT();
  const active = useActive();
  const theme = useApp((s) => s.theme);
  const setWritable = useApp((s) => s.setWritable);
  const writable = useApp((s) => !!s.writable[table.connectionId]);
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
  const production = active?.environment === "production";
  const keyless = !!data && data.primaryKey.length === 0;
  const editable = !!data && !keyless && !active?.readOnly;
  const count = countChanges(state);

  const rows = data ? visibleRows(data, state) : [];

  const canWrite = (column: Column) => editable && !column.generated;

  return (
    <>
      <div className="bar">
        {tabs}
        <form
          className="sp"
          onSubmit={(e) => {
            e.preventDefault();
            void load(table, filter);
          }}
        >
          <input aria-label={t("Filter rows")} placeholder={t("Filter: status = 'paid'")} className="mono" style={{ width: 220 }} value={filter} onChange={(e) => setFilter(e.target.value)} />
        </form>
        <button className="btn" disabled={!editable} onClick={() => addRow(table)}>{t("Add row")}</button>
        {count > 0 && (
          <button className="btn pri" onClick={() => void openReview(table)}>
            {count === 1 ? t("Review 1 change") : t("Review {0} changes", count)}
          </button>
        )}
      </div>
      {active?.readOnly ? (
        <div className="banner">
          <b>{t("Read-only connection")}</b>
          <span className="mu">{t("Edit the connection to allow writing.")}</span>
        </div>
      ) : (
        production && (
          <div className="banner">
            <b>{t("Production")}</b>
            <span className="mu">{t(writable ? "Writing is enabled for this session." : "Read-only until you enable writing.")}</span>
            <button className="btn sp" style={{ height: 28 }} onClick={() => void setWritable(!writable)}>
              {t(writable ? "Back to read-only" : "Enable writing")}
            </button>
          </div>
        )
      )}
      {keyless && <div className="note-line">{t("This table has no primary key, so its rows cannot be edited.")}</div>}
      {loadError && (
        <div className="note-line">
          <div className="err" role="alert">
            <span className="mono">{t(loadError.message)}</span>
            {loadError.hint && <div>{t(loadError.hint)}</div>}
          </div>
        </div>
      )}
      {!data ? (
        <div className="state" role="status">
          {loading && <img className="wait" src={walker(theme)} alt="" style={{ height: 56, imageRendering: "pixelated" }} />}
        </div>
      ) : (
        <div className="data grid" aria-busy={loading}>
          <table>
            <thead>
              <tr>
                <th>{t("change")}</th>
                {data.columns.map((column) => <th key={column.name} title={column.dataType}>{column.name}</th>)}
              </tr>
            </thead>
            <tbody>
              {rows.map((row) => {
                const pending = changed[row.id];
                const deleted = !!pending?.deleted;
                return (
                  <tr key={row.id}>
                    <td>
                      {deleted ? <span className="chip bad">{t("deleted")}</span> : pending && <span className="chip on">{t("edited")}</span>}
                      {editable && row.key && (
                        <button className="row-act" title={t(deleted ? "Keep row" : "Delete row")} aria-label={t(deleted ? "Keep row" : "Delete row")} onClick={() => change(table, (p) => toggleDelete(p, row))}>
                          {deleted ? "↺" : "×"}
                        </button>
                      )}
                    </td>
                    {data.columns.map((column) => {
                      const edited = !deleted && !!pending && column.name in pending.values;
                      const original: Cell = pending ? pending.original[column.name] : row.original[column.name];
                      return (
                        <CellView
                          key={column.name}
                          label={column.name}
                          value={edited ? pending.values[column.name] : original}
                          old={edited ? original : undefined}
                          deleted={deleted}
                          onChange={canWrite(column) && row.key && !deleted && !row.clipped.has(column.name) ? (value) => change(table, (p) => setValue(p, row, column.name, value)) : undefined}
                        />
                      );
                    })}
                  </tr>
                );
              })}
              {added.map((row) => (
                <tr key={`new ${row.id}`}>
                  <td>
                    <span className="chip">{t("new")}</span>
                    <button className="row-act" title={t("Delete row")} aria-label={t("Delete row")} onClick={() => change(table, (p) => removeAdded(p, row.id))}>×</button>
                  </td>
                  {data.columns.map((column) => (
                    <CellView
                      key={column.name}
                      label={column.name}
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
      {review && <ReviewPanel table={table} />}
      {!review && state.applyError && (
        <div className="note-line">
          <div className="err" role="alert">{t(state.applyError.message)}</div>
        </div>
      )}
    </>
  );
}
