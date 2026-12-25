import { useState } from "react";
import { engineOf } from "../../app/engines";
import { useActive, useApp, useT } from "../../app/store";
import { noQuery } from "../documents/find";
import { useDocuments } from "../documents/store";
import type { ExportFormat, ExportSource } from "../../ipc";
import { canExport, resultWarnings, useExport } from "./export";
import { ImportPanel } from "./ImportPanel";
import { KeyTransfer } from "./KeyTransfer";
import { useTableList } from "./tables";
import { Waiting } from "./Waiting";

export function TransferScreen() {
  const keys = engineOf(useActive()).keyValue;
  if (keys) return <KeyTransfer />;
  return (
    <main className="main">
      <div style={{ display: "flex", gap: 10, alignItems: "flex-start" }}>
        <ImportPanel />
        <ExportPanel />
      </div>
      <Progress />
    </main>
  );
}

const body = { padding: 16, display: "flex", flexDirection: "column", gap: 12 } as const;

function ExportPanel() {
  const t = useT();
  const active = useActive();
  const tables = useTableList();
  const label = useApp((s) => s.tabs.find((tab) => tab.id === s.tabId)!.label);
  const run = useApp((s) => {
    const current = s.runs[s.tabId];
    return current && current.connectionId === s.activeId ? current : undefined;
  });
  const phase = useExport((s) => s.phase);
  const [picked, setPicked] = useState<string | null>(null);
  const [chosen, setFormat] = useState<ExportFormat>("csv");
  const engine = engineOf(active).id;
  const cassandra = engine === "cassandra";
  const documents = !!engineOf(active).documents;
  const found = useDocuments((s) => (s.selected ?? null));
  const shown = documents && found && found.connectionId === active?.id && found.query ? found : null;
  const [columnNames, setColumnNames] = useState(true);
  const [guardFormulas, setGuardFormulas] = useState(true);

  const result = canExport(run) ? run : null;
  const options = [
    ...(result ? [{ value: "results", text: t("Results of {0}", label) }] : []),
    ...(shown ? [{ value: "shown", text: t("Shown query: {0}", `${shown.database}.${shown.name}`) }] : []),
    ...tables.map((x) => ({ value: JSON.stringify([x.schema, x.table]), text: t(documents ? "Collection: {0}" : "Table: {0}", `${x.schema}.${x.table}`) })),
  ];
  // Falls back to the first source when the picked one is gone.
  const value = options.find((o) => o.value === picked)?.value ?? options[0]?.value;
  // CQL inserts are written from the server's values, which a result no longer has.
  const sqlInserts = ["postgres", "mysql", "sqlserver", "oracle"].includes(engine) || (cassandra && value !== "results");
  const format = chosen === "sql" && !sqlInserts ? "csv" : chosen;
  const cql = cassandra && format === "sql";

  const source = (): ExportSource => {
    if (value === "results") return { kind: "results", name: label, columns: result!.columns, rows: result!.rows, binary: result!.binary, types: result!.types };
    if (value === "shown") return { kind: "documents", collection: { database: shown!.database, name: shown!.name }, query: shown!.query! };
    const [schema, table] = JSON.parse(value!) as [string, string];
    return documents ? { kind: "documents", collection: { database: schema, name: table }, query: noQuery } : { kind: "table", schema, table };
  };

  return (
    <section className="panel" style={{ flex: 1 }} aria-label={t("Export")}>
      <div className="bar"><b>{t("Export")}</b></div>
      <div style={body}>
        <label className="field">
          {t("Source")}
          <select value={value ?? ""} disabled={!value} onChange={(e) => setPicked(e.target.value)}>
            {options.map((o) => <option key={o.value} value={o.value}>{o.text}</option>)}
          </select>
        </label>
        <label className="field">
          {t("File format")}
          <select value={format} onChange={(e) => setFormat(e.target.value as ExportFormat)}>
            <option value="csv">CSV</option>
            <option value="json">JSON</option>
            {sqlInserts && <option value="sql">{cassandra ? t("CQL inserts") : t("SQL inserts")}</option>}
          </select>
        </label>
        {!documents && !cql && (
          <label className="check">
            <input type="checkbox" checked={columnNames} onChange={(e) => setColumnNames(e.target.checked)} />
            {t("Include column names")}
          </label>
        )}
        {documents && <span className="mu">{t("Documents are written as extended JSON, which keeps their types.")}</span>}
        {cql && <span className="mu">{t("This is not a backup: the schema, time-to-live and write times are left out, and the table is not read at one moment. Running the file replaces rows that have the same key.")}</span>}
        {format === "csv" && (
          <label className="check" title={t("Adds ' before values that a spreadsheet would run as a formula.")}>
            <input type="checkbox" checked={guardFormulas} onChange={(e) => setGuardFormulas(e.target.checked)} />
            {t("Protect spreadsheet formulas")}
          </label>
        )}
        {value === "results" && format === "sql" && <span className="mu">{t("Inserts go into a table named {0}.", "exported_rows")}</span>}
        {value === "results" &&
          resultWarnings(result!).map(([key, ...args]) => (
            <div key={key} className="err" role="alert">{t(key, ...args)}</div>
          ))}
        <button
          className="btn pri"
          style={{ justifyContent: "center" }}
          disabled={!value || phase !== "idle"}
          onClick={() => void useExport.getState().start(active!.id, source(), { format, columnNames: documents || columnNames, guardFormulas })}
        >
          {t("Export file")}
        </button>
      </div>
    </section>
  );
}

function Progress() {
  const t = useT();
  const { phase, startedAt, cancel } = useExport();
  if (phase !== "writing") return null;
  return <Waiting title={t("Exporting…")} startedAt={startedAt} onCancel={() => void cancel()} />;
}
