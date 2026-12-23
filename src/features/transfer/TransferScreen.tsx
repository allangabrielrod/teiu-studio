import { useEffect, useState } from "react";
import { useActive, useApp, useT } from "../../app/store";
import type { ExportFormat, ExportSource } from "../../ipc";
import { walker } from "../../theme";
import { canExport, resultWarnings, useExport } from "./export";

export function TransferScreen() {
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

/** Disabled until importing works. */
function ImportPanel() {
  const t = useT();
  return (
    <section className="panel" style={{ flex: 1 }} aria-label={t("Import")}>
      <div className="bar"><b>{t("Import")}</b></div>
      <div style={body}>
        <span className="mu">{t("Not available yet")}</span>
        <button className="btn" style={{ justifyContent: "center" }} disabled title={t("Not available yet")}>{t("Choose file")}</button>
      </div>
    </section>
  );
}

function ExportPanel() {
  const t = useT();
  const active = useActive();
  const tables = useApp((s) => (s.activeId && s.connected[s.activeId] && s.completion[s.activeId]) || []);
  const label = useApp((s) => s.tabs.find((tab) => tab.id === s.tabId)!.label);
  const run = useApp((s) => {
    const current = s.runs[s.tabId];
    return current && current.connectionId === s.activeId ? current : undefined;
  });
  const phase = useExport((s) => s.phase);
  const [picked, setPicked] = useState<string | null>(null);
  const [format, setFormat] = useState<ExportFormat>("csv");
  const [columnNames, setColumnNames] = useState(true);
  const [guardFormulas, setGuardFormulas] = useState(true);

  const result = canExport(run) ? run : null;
  const options = [
    ...(result ? [{ value: "results", text: t("Results of {0}", label) }] : []),
    ...tables.map((x) => ({ value: JSON.stringify([x.schema, x.table]), text: t("Table: {0}", `${x.schema}.${x.table}`) })),
  ];
  // Falls back to the first source when the picked one is gone.
  const value = options.find((o) => o.value === picked)?.value ?? options[0]?.value;

  const source = (): ExportSource => {
    if (value === "results") return { kind: "results", name: label, columns: result!.columns, rows: result!.rows };
    const [schema, table] = JSON.parse(value!) as [string, string];
    return { kind: "table", schema, table };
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
            <option value="sql">{t("SQL inserts")}</option>
          </select>
        </label>
        <label className="check">
          <input type="checkbox" checked={columnNames} onChange={(e) => setColumnNames(e.target.checked)} />
          {t("Include column names")}
        </label>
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
          onClick={() => void useExport.getState().start(active!.id, source(), { format, columnNames, guardFormulas })}
        >
          {t("Export file")}
        </button>
      </div>
    </section>
  );
}

/** The walking lizard, shown once writing takes longer than half a second. */
function Progress() {
  const t = useT();
  const theme = useApp((s) => s.theme);
  const { phase, startedAt, cancel } = useExport();
  const [now, setNow] = useState(() => performance.now());
  useEffect(() => {
    if (phase !== "writing") return;
    const timer = setInterval(() => setNow(performance.now()), 100);
    return () => clearInterval(timer);
  }, [phase]);
  if (phase !== "writing") return null;
  return (
    <div className="veil wait">
      <div className="dlg" role="status" style={{ alignItems: "center", textAlign: "center", width: 300 }}>
        <img src={walker(theme)} alt="" style={{ height: 56, imageRendering: "pixelated" }} />
        <b>{t("Exporting…")}</b>
        <span className="mu">{(Math.max(0, now - startedAt) / 1000).toFixed(1)} s</span>
        <button className="btn bad" onClick={() => void cancel()}>{t("Cancel")}</button>
      </div>
    </div>
  );
}
