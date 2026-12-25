import { useEffect, useState } from "react";
import { useActive, useApp, useDatabaseName, useT } from "../../app/store";
import { engineOf } from "../../app/engines";
import { api, toDbError, type DbError } from "../../ipc";
import { Diagram } from "./Diagram";
import { errorMessage } from "../../app/errors";

/**
 * The diagram of a schema of the active connection's database, or of the whole
 * database for MySQL and of a keyspace for Cassandra, which have nothing below it.
 */
export function DiagramScreen() {
  const t = useT();
  const id = useApp((s) => s.activeId);
  const connected = useApp((s) => !!(s.activeId && s.connected[s.activeId]));
  const database = useDatabaseName();
  const schemaless = ["mysql", "cassandra"].includes(engineOf(useActive()).id);
  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        {!id || !connected ? (
          <div className="state"><span className="mu">{t("Not connected: no schema to show")}</span></div>
        ) : !schemaless ? (
          <SchemaPicker key={JSON.stringify([id, database])} connectionId={id} database={database} />
        ) : database ? (
          <Diagram key={JSON.stringify([id, database])} connectionId={id} database={database} schema={database} lead={<b>{database}</b>} />
        ) : (
          <div className="state"><span className="mu">{t("Choose a database to see its diagram")}</span></div>
        )}
      </section>
    </main>
  );
}

function SchemaPicker({ connectionId, database }: { connectionId: string; database: string }) {
  const t = useT();
  /** Changes on Refresh, so the list is read again. */
  const version = useApp((s) => s.treeVersion[connectionId] ?? 0);
  const [schemas, setSchemas] = useState<string[] | null>(null);
  const [error, setError] = useState<DbError | null>(null);
  const active = useActive();
  const engine = engineOf(active).id;
  // Each engine has its own default schema; Oracle's is the user's.
  const [picked, setPicked] = useState(engine === "sqlserver" ? "dbo" : engine === "oracle" ? active!.user.toUpperCase() : "public");

  useEffect(() => {
    api.treeChildren(connectionId, { kind: "schemas", database }).then(
      (nodes) => {
        setSchemas(nodes.map((n) => n.label));
        setError(null);
      },
      (failure) => setError(toDbError(failure)),
    );
  }, [connectionId, database, version]);

  // Falls back to the first schema when the picked one does not exist.
  const schema = schemas?.includes(picked) ? picked : schemas?.[0];
  if (!schema) {
    return (
      <div className="state" role="status">
        {error ? <span className="err mono">{errorMessage(t, error)}</span> : schemas && <span className="mu">{t("No schemas in this database")}</span>}
      </div>
    );
  }
  const lead = (
    <>
      <b>{database} · {schema}</b>
      <select aria-label={t("Schema")} value={schema} onChange={(e) => setPicked(e.target.value)}>
        {schemas!.map((name) => <option key={name} value={name}>{name}</option>)}
      </select>
    </>
  );
  return <Diagram key={schema} connectionId={connectionId} database={database} schema={schema} lead={lead} />;
}
