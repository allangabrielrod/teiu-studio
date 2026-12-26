import { useEffect, useState } from "react";
import { useActive, useApp, useT } from "../../app/store";
import { errorMessage } from "../../app/errors";
import { api, toDbError, type DbError, type DumpOptions, type DumpTable } from "../../ipc";
import { Code } from "../code/Code";
import { useBackup } from "./backup";
import { dumpFileName, initialOptions, quickOptions, selection, tableKey, type Choices } from "./dump";

/** Long enough for several boxes to be checked before the server is asked. */
const PREVIEW_DELAY = 400;

/** The SQL dump tab: what goes into the script, how it is written, and its start. */
export function DumpPanel({ database }: { database: string }) {
  const t = useT();
  const id = useActive()?.id;
  const connected = useApp((s) => !!s.activeId && !!s.connected[s.activeId]);
  const version = useApp((s) => (s.activeId ? (s.treeVersion[s.activeId] ?? 0) : 0));
  const language = useApp((s) => s.language);
  const running = useBackup((s) => s.running);
  /** The tools do not work: the notice above says why, and the preview waits for them. */
  const unavailable = useBackup((s) => !!s.problem);
  const picked = useBackup((s) => s.only);
  const only = picked && picked.connectionId === id && picked.database === database ? picked : null;
  const [tables, setTables] = useState<DumpTable[] | null>(null);
  const [failed, setFailed] = useState<DbError | null>(null);
  const [choices, setChoices] = useState<Choices>({});
  const [quick, setQuick] = useState(false);
  const [custom, setCustom] = useState<DumpOptions>(initialOptions);
  const [typed, setTyped] = useState<string | null>(null);
  const [preview, setPreview] = useState("");

  useEffect(() => {
    if (!id || !connected) return setTables(null);
    let stale = false;
    api.listDumpTables(id, database).then(
      (found) => !stale && (setTables(found), setFailed(null)),
      (error) => !stale && setFailed(toDbError(error)),
    );
    return () => void (stale = true);
  }, [id, connected, database, version]);

  const options = quick ? quickOptions : custom;
  const rows = tables ? (quick ? selection(tables, {}, null) : selection(tables, choices, only)) : [];
  const chosen = rows.filter((r) => r.structure || r.data);
  const empty = !!tables && chosen.length === 0;
  const schemas = new Set(rows.map((r) => r.schema));
  const partial = !!tables && rows.some((r) => !r.structure);
  const fileName = typed ?? dumpFileName(database, options.gzip);
  // The names and boxes, so that the preview follows them and nothing else.
  const request = JSON.stringify([chosen, options]);

  useEffect(() => {
    setPreview("");
    if (!id || !connected || unavailable || !chosen.length) return;
    let stale = false;
    const timer = setTimeout(() => {
      api.previewSqlDump(id, database, chosen, options).then(
        (text) => !stale && setPreview(text),
        (error) => !stale && setPreview(errorMessage(t, toDbError(error))),
      );
    }, PREVIEW_DELAY);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [id, connected, unavailable, database, request]);

  const check = (key: string, box: "structure" | "data", value: boolean) => {
    // Checking a box of the Quick method starts a custom choice from everything.
    if (quick) {
      setQuick(false);
      useBackup.getState().selectAll();
      setChoices({ [key]: { [box]: value } });
    } else setChoices({ ...choices, [key]: { ...choices[key], [box]: value } });
  };
  const set = (changed: Partial<DumpOptions>) => setCustom({ ...custom, ...changed });
  const toggle = (option: "drop" | "createDatabase" | "owners" | "gzip", label: string) => (
    <label className="check">
      <input
        type="checkbox"
        checked={custom[option]}
        onChange={(e) => {
          set({ [option]: e.target.checked });
          if (option === "gzip") setTyped((name) => name && name.replace(/(\.gz)?$/, e.target.checked ? ".gz" : ""));
        }}
      />
      {t(label)}
    </label>
  );

  return (
    <div className="dump">
      <div className="dump-main">
        <section className="panel dump-tables" aria-label={t("Tables")}>
          <div className="bar">
            <b>{t("Tables")}</b>
            <span className="mu">{schemas.size === 1 ? `${database} · ${[...schemas][0]}` : database}</span>
            <button
              className="btn sp"
              onClick={() => {
                setChoices({});
                useBackup.getState().selectAll();
              }}
            >
              {t("Select all")}
            </button>
          </div>
          <div className="history">
            <table>
              <thead>
                <tr><th>{t("Table")}</th><th>{t("Structure")}</th><th>{t("Data")}</th><th>{t("Rows")}</th></tr>
              </thead>
              <tbody>
                {rows.map((row, i) => {
                  const key = tableKey(row);
                  const label = schemas.size > 1 ? `${row.schema}.${row.name}` : row.name;
                  return (
                    <tr key={key}>
                      <td>{label}</td>
                      <td><input type="checkbox" aria-label={t("Structure of {0}", label)} checked={row.structure} onChange={(e) => check(key, "structure", e.target.checked)} /></td>
                      <td><input type="checkbox" aria-label={t("Data of {0}", label)} checked={row.data} onChange={(e) => check(key, "data", e.target.checked)} /></td>
                      <td>{tables![i].rows === null ? "—" : tables![i].rows!.toLocaleString(language)}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            {tables?.length === 0 && <div className="state"><span className="mu">{t("No tables")}</span></div>}
            {failed && <div className="err" role="alert">{errorMessage(t, failed)}</div>}
          </div>
        </section>
        <section className="panel dump-preview" aria-label={t("Preview")}>
          <div className="bar"><b>{t("Preview")}</b></div>
          <div className="code"><pre><Code code={preview} engine="postgres" /></pre></div>
        </section>
      </div>
      <section className="panel dump-options" aria-label={t("Options")}>
        <div className="bar"><b>{t("Options")}</b></div>
        <div className="panel-body">
          <label className="field">
            {t("Method")}
            <select value={quick ? "quick" : "custom"} onChange={(e) => setQuick(e.target.value === "quick")}>
              <option value="custom">{t("Custom")}</option>
              <option value="quick">{t("Quick")}</option>
            </select>
          </label>
          {quick ? (
            <div className="mu">{t("Quick dumps every table, with structure and data, in one .sql file.")}</div>
          ) : (
            <>
              <label className="field">
                {t("Write data as")}
                <select value={custom.format} onChange={(e) => set({ format: e.target.value as DumpOptions["format"] })}>
                  <option value="insert">{t("INSERT statements")}</option>
                  <option value="columns">{t("INSERT with column names")}</option>
                  <option value="copy">{t("COPY (faster, PostgreSQL only)")}</option>
                </select>
              </label>
              <label className="field">
                {t("Rows per INSERT")}
                <select value={custom.rowsPerInsert} disabled={custom.format === "copy"} onChange={(e) => set({ rowsPerInsert: Number(e.target.value) })}>
                  {[100, 1, 1000].map((n) => <option key={n} value={n}>{n}</option>)}
                </select>
              </label>
              {toggle("drop", "Add DROP … IF EXISTS before creating")}
              {toggle("createDatabase", "Include CREATE DATABASE")}
              {toggle("owners", "Include owners and permissions")}
              {toggle("gzip", "Compress with gzip")}
            </>
          )}
          {partial && !empty && <div className="mu">{t("Types, functions and tables that are not selected are not in the file.")}</div>}
          <label className="field dump-name">
            {t("File name")}
            <input value={fileName} onChange={(e) => setTyped(e.target.value)} />
          </label>
          <div className="mu">{t("The file is not encrypted.")}</div>
          {empty && <div className="dump-empty" role="alert">{t("Select at least one table.")}</div>}
          <button
            className="btn pri"
            disabled={!connected || unavailable || !chosen.length || !!running || !fileName.trim()}
            onClick={() => void useBackup.getState().exportDump(id!, { database, tables: chosen, options, fileName: fileName.trim() })}
          >
            {t("Export dump")}
          </button>
        </div>
      </section>
    </div>
  );
}
