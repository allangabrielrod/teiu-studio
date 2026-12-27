import { useRef, useState } from "react";
import { engineOf } from "../../app/engines";
import { useActive, useApp, useDatabaseName, useT } from "../../app/store";
import { api, toDbError, type ColumnDefinition, type DbError } from "../../ipc";
import { Code } from "../code/Code";
import { tableRef, type OpenTable } from "./store";
import { errorDetail, errorMessage } from "../../app/errors";
import { useUnsaved } from "../update/unsaved";

interface Props {
  table: OpenTable;
  onClose(): void;
  onAdded(): void;
}

/** The new column's form. It only applies the SQL it has shown. */
export function AddColumn({ table, onClose, onAdded }: Props) {
  const t = useT();
  const active = useActive();
  const database = useDatabaseName();
  const writable = useApp((s) => !!s.writable[table.connectionId]);
  const [column, setColumn] = useState<ColumnDefinition>({ name: "", dataType: "", nullable: true, default: null });
  const [review, setReview] = useState<{ sql: string; column: ColumnDefinition } | null>(null);
  const [error, setError] = useState<DbError | null>(null);
  const [applying, setApplying] = useState(false);
  const edits = useRef(0);
  useUnsaved(!!column.name || !!column.dataType || !!column.default);

  // A Cassandra column is added empty: it has no default and cannot be required.
  const cassandra = engineOf(active).id === "cassandra";
  const blocked = !active || active.readOnly || (active.environment === "production" && !writable);

  const change = (part: Partial<ColumnDefinition>) => {
    edits.current++;
    setColumn({ ...column, ...part });
    // The SQL shown no longer says what the form holds.
    setReview(null);
    setError(null);
  };

  const preview = async () => {
    const asked = edits.current;
    try {
      const sql = await api.previewAddColumn(table.connectionId, tableRef(table), column);
      if (asked === edits.current) setReview({ sql, column });
    } catch (failure) {
      if (asked === edits.current) setError(toDbError(failure));
    }
  };

  const apply = async () => {
    if (!review) return;
    setApplying(true);
    setError(null);
    try {
      await api.addColumn(table.connectionId, tableRef(table), review.column);
      onAdded();
    } catch (failure) {
      setError(toDbError(failure));
      setApplying(false);
    } finally {
      useApp.getState().historyChanged();
    }
  };

  return (
    <div className="review">
      <form
        className="bar wrap"
        onSubmit={(e) => {
          e.preventDefault();
          void preview();
        }}
      >
        <input aria-label={t("Name")} placeholder={t("Name")} className="mono" autoFocus disabled={applying} value={column.name} onChange={(e) => change({ name: e.target.value })} />
        <input aria-label={t("type")} placeholder={cassandra ? t("Type: list<text>") : t("Type: numeric(10,2)")} className="mono" disabled={applying} value={column.dataType} onChange={(e) => change({ dataType: e.target.value })} />
        {!cassandra && (
          <>
            <input aria-label={t("Default value")} placeholder={t("Default value")} className="mono" disabled={applying} value={column.default ?? ""} onChange={(e) => change({ default: e.target.value || null })} />
            <label className="check">
              <input type="checkbox" disabled={applying} checked={column.nullable} onChange={(e) => change({ nullable: e.target.checked })} />
              {t("nullable")}
            </label>
          </>
        )}
        <button type="button" className="btn sp" disabled={applying} onClick={onClose}>{t("Cancel")}</button>
        <button type="submit" className="btn" disabled={applying || !column.name || !column.dataType.trim()}>{t("Review SQL")}</button>
      </form>
      {review && (
        <>
          <div className="bar">
            <b>{t("Review changes")}</b>
            {blocked && <span className="mu">{t("Read-only until you enable writing.")}</span>}
            <button className="btn pri sp" disabled={applying || blocked} onClick={() => void apply()}>
              {applying && <span className="spin small" />}
              {t("Apply to {0}", database)}
            </button>
          </div>
          <div className="code">
            <pre><Code code={review.sql} engine={active?.engine} /></pre>
          </div>
        </>
      )}
      {error && (
        <div className="note-line">
          <div className="err" role="alert">
            <div className="mono">{errorMessage(t, error)}</div>
            {error.detail && <div className="mono">{errorDetail(t, error)}</div>}
            {error.hint && <div>{t(error.hint)}</div>}
          </div>
        </div>
      )}
    </div>
  );
}
