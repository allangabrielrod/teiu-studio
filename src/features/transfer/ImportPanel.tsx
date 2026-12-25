import { useEffect, useState } from "react";
import { engineOf, worksWith } from "../../app/engines";
import { useActive, useApp, useT } from "../../app/store";
import { api, type ImportTarget } from "../../ipc";
import { ConfirmDialog } from "../results/ConfirmDialog";
import { useTableList } from "./tables";
import { useImport, type ImportResult } from "./import";
import { Waiting } from "./Waiting";
import { errorDetail, errorMessage } from "../../app/errors";

const cassandraIrreversible = "Cassandra has no transaction: the statements run one at a time, and if the import stops, what ran before stays. An INSERT or UPDATE replaces the values of a row that has the same key.";
const sqlServerIrreversible = "Some of these batches may not be undone: they call procedures, run text, reach another server or take sequence numbers. If the import stops, what they did may stay.";
const oracleIrreversible = "Some of these statements cannot be undone: DDL commits, a PL/SQL block or a procedure may commit, and sequence numbers are not returned. If the import stops, what they did stays.";
const mysqlIrreversible = "Some of these statements cannot be undone: MySQL commits them right away, or their tables cannot roll back. If the import stops, what they did stays.";
const irreversibleNotes: Partial<Record<string, string>> = { sqlserver: sqlServerIrreversible, oracle: oracleIrreversible, cassandra: cassandraIrreversible };

export function ImportPanel() {
  const t = useT();
  const active = useActive();
  const connected = useApp((s) => !!s.activeId && !!s.connected[s.activeId]);
  const writable = useApp((s) => !!s.activeId && !!s.writable[s.activeId]);
  // Views and materialized views are listed for export, but rows cannot be imported into them.
  const tables = useTableList().filter((x) => !x.view);
  const { file, running, startedAt, pending, result, choose, start, decline, cancel } = useImport();
  const [picked, setPicked] = useState<string | null>(null);

  useEffect(
    () => api.onFileDrop(useImport.getState().pick, (error) => useApp.getState().notifyError(error)),
    [],
  );

  const options = tables.map((x) => ({ value: JSON.stringify([x.schema, x.table]), text: `${x.schema}.${x.table}` }));
  const value = options.find((o) => o.value === picked)?.value ?? options[0]?.value;
  const script = file?.format === "sql";
  const locked = !!active && active.environment === "production" && !writable;
  const blocked = !!active && (active.readOnly || locked);
  const engine = engineOf(active);
  const documents = !!engine.documents;
  const works = worksWith(engine, "import");

  const target = (): ImportTarget | null => {
    if (script) return null;
    const [schema, table] = JSON.parse(value!) as [string, string];
    return { schema, table };
  };

  return (
    <section className="panel" style={{ flex: 1 }} aria-label={t("Import")}>
      <div className="bar"><b>{t("Import")}</b></div>
      <div style={{ padding: 16, display: "flex", flexDirection: "column", gap: 12 }}>
        {!works && <span className="mu">{t("Import does not work with {0} yet.", engine.name)}</span>}
        <div className="drop">{file ? <b>{file.name}</b> : documents ? t("Drop a CSV or JSON file here") : engine.id === "cassandra" ? t("Drop a CSV, JSON or CQL file here") : t("Drop a CSV, JSON or SQL file here")}</div>
        <label className="field">
          {t(documents ? "Into collection" : "Into table")}
          <select value={value ?? ""} disabled={!value || script} onChange={(e) => setPicked(e.target.value)}>
            {options.map((o) => <option key={o.value} value={o.value}>{o.text}</option>)}
          </select>
        </label>
        {documents && (
          <span className="mu">{t("Without a replica set, a failed import leaves the documents added before the failure.")}</span>
        )}
        {script && <span className="mu">{t("A SQL file names its own tables.")}</span>}
        {script && engine.id === "mysql" && (
          <span className="mu">{t("MySQL commits statements such as CREATE, ALTER and DROP right away: a script that fails keeps them.")}</span>
        )}
        {script && engine.id === "sqlserver" && (
          <span className="mu">{t("The script runs batch by batch, at each GO, in one transaction. Sequence and identity numbers it takes are not returned if it fails.")}</span>
        )}
        {script && engine.id === "oracle" && (
          <span className="mu">{t("Oracle commits before and after CREATE, ALTER, DROP and TRUNCATE: a script that fails keeps what ran up to them.")}</span>
        )}
        {engine.id === "cassandra" && (
          <span className="mu">{t(script ? cassandraIrreversible : "Cassandra has no transaction: rows are inserted one at a time, and if the import stops, those before stay. A row whose key exists is refused, not replaced.")}</span>
        )}
        <button className="btn" style={{ justifyContent: "center" }} disabled={!connected || running || !works} onClick={() => void choose()}>
          {t("Choose file")}
        </button>
        {blocked && works && (
          <span className="mu">
            {active.readOnly ? t("This connection is read-only") : t("Read-only until you enable writing.")}
          </span>
        )}
        {locked && !active.readOnly && connected && works && (
          <button className="btn" style={{ justifyContent: "center" }} onClick={() => void useApp.getState().setWritable(true)}>
            {t("Enable writing")}
          </button>
        )}
        <button
          className="btn pri"
          style={{ justifyContent: "center" }}
          disabled={!file || !connected || blocked || running || (!script && !value) || !works}
          onClick={() => void start(active!.id, target())}
        >
          {t("Import file")}
        </button>
        {result && <Result result={result} documents={documents} />}
      </div>
      {running && <Waiting title={t("Importing…")} startedAt={startedAt} onCancel={() => void cancel()} />}
      {pending && pending.connectionId === active?.id && (
        <ConfirmDialog
          sql={pending.sql}
          risks={pending.risks}
          more={pending.more}
          note={pending.irreversible ? t(irreversibleNotes[engine.id] ?? mysqlIrreversible) : undefined}
          onConfirm={() => void start(pending.connectionId, pending.target, true)}
          onCancel={decline}
        />
      )}
    </section>
  );
}

function Result({ result, documents }: { result: ImportResult; documents: boolean }) {
  const t = useT();
  const engine = engineOf(useActive());
  if (!("error" in result)) {
    return (
      <div role="status">
        {result.format === "sql" && engine.id === "cassandra"
          ? t("Ran {0} statements from {1}", result.statements, result.file)
          : result.format === "sql"
          ? t("Ran {0} statements from {1} and inserted {2} rows", result.statements, result.file, result.rows)
          : t(documents ? "Imported {0} documents from {1}" : "Imported {0} rows from {1}", result.rows, result.file)}
      </div>
    );
  }
  const { error } = result;
  return (
    <div className="err" role="alert">
      {/* A connection lost at COMMIT leaves the outcome unknown. */}
      {error.partial ? (
        <b>{t("Part of the file was imported and stays in the database.")}</b>
      ) : (
        error.kind !== "connection" && <b>{t("Nothing was imported.")}</b>
      )}
      <div className="mono">{errorMessage(t, error)}</div>
      {error.line !== null && <div>{t("Line {0} of the file", error.line)}</div>}
      {error.detail && <div className="mono">{errorDetail(t, error)}</div>}
      {error.hint && <div>{t(error.hint)}</div>}
    </div>
  );
}
