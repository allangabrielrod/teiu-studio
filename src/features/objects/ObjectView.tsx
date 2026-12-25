/** The tab of one object: what it is, and its data, columns, indexes or definition. */
import { useEffect, useState } from "react";
import { errorMessage } from "../../app/errors";
import { useActive, useApp, useT } from "../../app/store";
import { api, toDbError, type DbError } from "../../ipc";
import { walker } from "../../theme";
import { Art } from "../../theme/Art";
import { Code } from "../code/Code";
import { Grid } from "../results/Grid";
import { usePreferences } from "../settings/preferences";
import { newQueryFor, openObject, exportDumpOf } from "./actions";
import { kindOf, nodeOf, useObjects, type ObjectTab, type ObjectView as View } from "./store";

const labels: Record<View, string> = { data: "Data", columns: "Columns", indexes: "Indexes", definition: "Definition" };

export function ObjectView({ object }: { object: ObjectTab }) {
  const t = useT();
  const setView = useObjects((s) => s.setView);
  const openTable = useApp((s) => s.openTable);
  const connected = useApp((s) => !!s.connected[object.connectionId]);
  const database = useApp((s) => s.databases[object.connectionId] ?? s.connections.find((c) => c.id === object.connectionId)?.database);
  const here = useApp((s) => s.activeId === object.connectionId);
  // A refresh of the tree reads the object again.
  const version = useApp((s) => s.treeVersion[object.connectionId] ?? 0);
  const { kind, schema, name, view } = object;
  const ready = here && connected && database === object.database;
  const Body = { data: Data, columns: Columns, indexes: Indexes, definition: Definition }[view];

  return (
    <>
      <div className="bar">
        <span className="mono">{schema}.{name}</span>
        <span className="chip">{t(kindOf(kind).label)}</span>
        <button className="btn sp" onClick={() => void newQueryFor(object)}>{t("New query")}</button>
        {kind === "table" && (
          <button className="btn" onClick={() => void openTable({ ...object })}>{t("Edit data")}</button>
        )}
        {kind === "table" ? (
          <button className="btn" onClick={() => void exportDumpOf(object)}>{t("Export SQL")}</button>
        ) : (
          <button className="btn" disabled title={t("Only tables can be exported")}>{t("Export SQL")}</button>
        )}
      </div>
      <div className="bar" role="tablist" style={{ minHeight: 40, paddingTop: 4, paddingBottom: 4 }}>
        {kindOf(kind).views.map((id) => (
          <button key={id} role="tab" aria-selected={id === view} className={`tab ${id === view ? "on" : ""}`} onClick={() => setView(object.id, id)}>
            {t(labels[id])}
          </button>
        ))}
      </div>
      {ready ? (
        <Body key={`${object.id}:${version}`} object={object} />
      ) : (
        <div className="state">
          <span className="mu">{connected && database !== object.database ? t("This object is in the database {0}.", object.database) : t("Not connected")}</span>
          <button className="btn pri" onClick={() => void openObject(object)}>{t("Connect")}</button>
        </div>
      )}
    </>
  );
}

/** Reads once when shown. */
function useRead<T>(read: () => Promise<T>) {
  const [state, setState] = useState<{ value?: T; error?: DbError }>({});
  useEffect(() => {
    let shown = true;
    read().then(
      (value) => shown && setState({ value }),
      (error) => shown && setState({ error: toDbError(error) }),
    );
    return () => void (shown = false);
    // The view is remounted for another object.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return state;
}

function Pending({ error }: { error?: DbError }) {
  const t = useT();
  const theme = useApp((s) => s.theme);
  if (!error) return <div className="state" role="status"><Art className="wait" svg={walker(theme)} height={56} /></div>;
  return (
    <div className="state">
      <div className="err" role="alert">
        <span className="mono">{errorMessage(t, error)}</span>
        {error.hint && <div>{t(error.hint)}</div>}
      </div>
    </div>
  );
}

const tableOf = ({ database, schema, name }: ObjectTab) => ({ database, schema, name });

function Data({ object }: { object: ObjectTab }) {
  const t = useT();
  const limit = usePreferences((s) => s.values.rowLimit);
  // Read in a read-only transaction of its own.
  const { value, error } = useRead(() => api.tableRows(object.connectionId, tableOf(object), "", limit));
  if (!value) return <Pending error={error} />;
  if (value.rows.length === 0) return <div className="state"><b>{t("0 rows")}</b></div>;
  return (
    <>
      <Grid columns={value.columns.map((c) => c.name)} rows={value.rows} />
      {value.truncated && <div className="note-line mu">{t("showing the first {0}", value.rows.length)}</div>}
    </>
  );
}

function Columns({ object }: { object: ObjectTab }) {
  const t = useT();
  const { value, error } = useRead(() => api.tableStructure(object.connectionId, tableOf(object)));
  if (!value) return <Pending error={error} />;
  return (
    <div className="data grid">
      <table>
        <thead><tr><th>{t("Name")}</th><th>{t("Type")}</th></tr></thead>
        <tbody>
          {value.columns.map((c) => <tr key={c.name}><td>{c.name}</td><td>{c.dataType}</td></tr>)}
        </tbody>
      </table>
    </div>
  );
}

function Indexes({ object }: { object: ObjectTab }) {
  const t = useT();
  const { value, error } = useRead(() => api.tableStructure(object.connectionId, tableOf(object)));
  if (!value) return <Pending error={error} />;
  if (value.indexes.length === 0) return <div className="state"><span className="mu">{t("No indexes")}</span></div>;
  return (
    <div className="data grid">
      <table>
        <thead><tr><th>{t("Name")}</th></tr></thead>
        <tbody>
          {value.indexes.map((i) => <tr key={i.name}><td>{i.name}</td></tr>)}
        </tbody>
      </table>
    </div>
  );
}

function Definition({ object }: { object: ObjectTab }) {
  const engine = useActive()?.engine;
  const { value, error } = useRead(() => api.objectDefinition(object.connectionId, nodeOf(object)));
  if (value === undefined) return <Pending error={error} />;
  return (
    <div className="definition">
      <pre className="mono"><Code code={value} engine={engine} /></pre>
    </div>
  );
}
