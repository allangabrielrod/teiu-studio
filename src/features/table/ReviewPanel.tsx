import { useDatabaseName, useActive, useApp, useT } from "../../app/store";
import { engineOf } from "../../app/engines";
import { tableKey, useTables, type OpenTable } from "./store";
import { errorDetail, errorMessage } from "../../app/errors";

/** Highlights the string literals of a statement, and its leading command. */
export function Statement({ sql }: { sql: string }) {
  const parts = sql.split(/(N'(?:[^']|'')*'|E?'(?:[^'\\]|''|\\.)*'|"(?:[^"]|"")*")/);
  return (
    <>
      {parts.map((part, i) => {
        if (i % 2) return part.startsWith('"') ? part : <span key={i} className="s">{part}</span>;
        return part.split(/\b(BEGIN TRANSACTION|BEGIN|COMMIT|IF NOT EXISTS|IF EXISTS|IF|UPDATE|INSERT INTO|DELETE FROM|SET|WHERE|AND|VALUES|DEFAULT VALUES|ALTER TABLE|ADD COLUMN|ADD|WITH VALUES|DEFAULT|NOT NULL|NULL)\b/).map((word, j) =>
          j % 2 ? <span key={`${i}:${j}`} className="k">{word}</span> : word,
        );
      })}
    </>
  );
}

export function ReviewPanel({ table }: { table: OpenTable }) {
  const t = useT();
  const active = useActive();
  const database = useDatabaseName();
  const writable = useApp((s) => !!s.writable[table.connectionId]);
  const { review, applying, applyError } = useTables((s) => s.tables[tableKey(table)])!;
  const { closeReview, apply } = useTables();
  if (!review || !active) return null;

  const blocked = active.readOnly || (active.environment === "production" && !writable);
  const engine = engineOf(active).id;
  const cassandra = engine === "cassandra";
  // Oracle starts a transaction on its own, and its `BEGIN` opens a PL/SQL block.
  const begin = engine === "oracle" ? [] : [engine === "sqlserver" ? "BEGIN TRANSACTION;" : "BEGIN;"];
  const lines = cassandra ? review.statements : [...begin, ...review.statements, "COMMIT;"];
  // A value may span lines, so the numbers follow the text and not the statements.
  const count = lines.join("\n").split("\n").length;

  return (
    <div className="review">
      <div className="bar wrap">
        <b>{t("Review changes")}</b>
        {blocked && <span className="mu">{t("Read-only until you enable writing.")}</span>}
        <button className="btn sp" disabled={applying} onClick={() => closeReview(table)}>{t("Keep editing")}</button>
        <button className="btn pri" disabled={applying || blocked} onClick={() => void apply(table)}>
          {applying && <span className="spin small" />}
          {t("Apply to {0}", database)}
        </button>
      </div>
      {cassandra && <div className="note-line mu">{t("Cassandra has no transaction: the statements run one at a time, and those before one that fails stay applied. A changed value no longer expires with the rest of its row.")}</div>}
      {applyError && (
        <div className="note-line">
          <div className="err" role="alert">
            {/* A connection lost at COMMIT leaves the outcome unknown. */}
            {applyError.kind !== "connection" && !applyError.partial && <b>{t("Nothing was applied. Your edits are kept.")}</b>}
            <div className="mono">{errorMessage(t, applyError)}</div>
            {applyError.detail && <div className="mono">{errorDetail(t, applyError)}</div>}
            {applyError.hint && <div>{t(applyError.hint)}</div>}
          </div>
        </div>
      )}
      <div className="code">
        <div className="ln">{Array.from({ length: count }, (_, i) => i + 1).join("\n")}</div>
        <pre>
          {lines.map((sql, i) => (
            <div key={i}><Statement sql={sql} /></div>
          ))}
        </pre>
      </div>
    </div>
  );
}
