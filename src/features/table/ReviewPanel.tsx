import { useEffect, useMemo, useRef, useState } from "react";
import { useDatabaseName, useActive, useApp, useT } from "../../app/store";
import { engineOf } from "../../app/engines";
import { diffRows } from "./diff";
import { DiffView, type DiffLayout } from "./DiffView";
import { TableBanner } from "./TableBanner";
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
  const { review, applying, applyError, data, changed, added } = useTables((s) => s.tables[tableKey(table)])!;
  const { closeReview, apply } = useTables();
  const [tab, setTab] = useState<"diff" | "sql">("diff");
  const [layout, setLayout] = useState<DiffLayout>("unified");
  const dialog = useRef<HTMLElement>(null);
  const keep = useRef<HTMLButtonElement>(null);
  // An edit closes the review, so these are the edits its statements were written from.
  const files = useMemo(() => (data ? diffRows(data, { changed, added }) : []), [data, changed, added]);

  // The review covers the table: what is under it must not take the keyboard.
  useEffect(() => {
    const covered = [...(dialog.current?.parentElement?.children ?? [])].filter((node) => node !== dialog.current);
    covered.forEach((node) => node.setAttribute("inert", ""));
    keep.current?.focus();
    return () => covered.forEach((node) => node.removeAttribute("inert"));
  }, []);

  if (!review || !active) return null;

  const blocked = active.readOnly || (active.environment === "production" && !writable);
  const engine = engineOf(active).id;
  const cassandra = engine === "cassandra";
  // Oracle starts a transaction on its own, and its `BEGIN` opens a PL/SQL block.
  const begin = engine === "oracle" ? [] : [engine === "sqlserver" ? "BEGIN TRANSACTION;" : "BEGIN;"];
  const lines = cassandra ? review.statements : [...begin, ...review.statements, "COMMIT;"];
  const total = (side: "plus" | "minus") => files.reduce((sum, file) => sum + file[side], 0);
  const tabButton = (id: typeof tab, label: string) => (
    <button className={`tab ${tab === id ? "on" : ""}`} aria-pressed={tab === id} onClick={() => setTab(id)}>{label}</button>
  );
  const layoutButton = (id: DiffLayout, label: string) => (
    <button className={layout === id ? "on" : ""} aria-pressed={layout === id} onClick={() => setLayout(id)}>{label}</button>
  );

  return (
    <section className="gd" aria-label={t("Review changes")} ref={dialog}>
      <div className="bar wrap">
        <b>{t("Review changes")}</b>
        <span className="mu">{files.length === 1 ? t("1 changed row") : t("{0} changed rows", files.length)}</span>
        <span className="gplus mono">+{total("plus")}</span>
        <span className="gminus mono">−{total("minus")}</span>
        {active.readOnly && <span className="mu">{t("Read-only until you enable writing.")}</span>}
        <button ref={keep} className="btn sp" disabled={applying} onClick={() => closeReview(table)}>{t("Keep editing")}</button>
        <button className="btn pri" disabled={applying || blocked} onClick={() => void apply(table)}>
          {applying && <span className="spin small" />}
          {t("Apply to {0}", database)}
        </button>
      </div>
      {!active.readOnly && <TableBanner connectionId={table.connectionId} />}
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
      <div className="bar tabbar">
        {tabButton("diff", t("Diff"))}
        {tabButton("sql", "SQL")}
        {tab === "diff" && (
          <span className="gseg sp">
            {layoutButton("unified", t("Unified"))}
            {layoutButton("split", t("Side by side"))}
          </span>
        )}
      </div>
      {tab === "diff" ? (
        <DiffView table={table.name} files={files} layout={layout} />
      ) : (
        <div className="gbody">
          <div className="gsql mono">
            {lines.map((sql, i) => (
              <div key={i} className="sl"><span><Statement sql={sql} /></span></div>
            ))}
          </div>
        </div>
      )}
    </section>
  );
}
