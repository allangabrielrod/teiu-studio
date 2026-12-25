import { useCallback, useEffect, useRef, useState } from "react";
import { engineOf } from "../../app/engines";
import { useActive, useApp, useT } from "../../app/store";
import { api, toDbError, type DbError, type TableKeys, type TableStructure } from "../../ipc";
import { walker } from "../../theme";
import { AddColumn } from "./AddColumn";
import { tableRef, type OpenTable } from "./store";
import { TableBanner } from "./TableBanner";
import type { ViewProps } from "./TableScreen";
import { Art } from "../../theme/Art";
import { errorMessage } from "../../app/errors";

function useStructure(table: OpenTable) {
  const [structure, setStructure] = useState<TableStructure | null>(null);
  const [error, setError] = useState<DbError | null>(null);
  const latest = useRef(0);
  const load = useCallback(async () => {
    const number = ++latest.current;
    try {
      const loaded = await api.tableStructure(table.connectionId, tableRef(table));
      if (number !== latest.current) return;
      setStructure(loaded);
      setError(null);
    } catch (failure) {
      if (number === latest.current) setError(toDbError(failure));
    }
    // The view is remounted for another table.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => void load(), [load]);
  return { structure, error, load };
}

/** Which columns of a Cassandra table's key place a row on a node, and which order it there. */
function useKeys(table: OpenTable, cassandra: boolean) {
  const [keys, setKeys] = useState<TableKeys | null>(null);
  useEffect(() => {
    if (!cassandra) return;
    const quoted = (name: string) => `"${name.replace(/"/g, '""')}"`;
    api.tableKeys(table.connectionId, `SELECT * FROM ${quoted(table.schema)}.${quoted(table.name)}`).then(setKeys, () => setKeys(null));
    // The view is remounted for another table.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cassandra]);
  return keys;
}

export function StructureView({ table, tabs }: ViewProps) {
  const t = useT();
  const active = useActive();
  const theme = useApp((s) => s.theme);
  const refresh = useApp((s) => s.refresh);
  const { structure, error, load } = useStructure(table);
  const [adding, setAdding] = useState(false);
  const keys = useKeys(table, engineOf(active).id === "cassandra");
  const role = (name: string) => {
    if (keys?.partition.includes(name)) return t("partition key");
    const clustering = keys?.clustering.find((key) => key.name === name);
    return clustering ? t("clustering {0}", clustering.descending ? "desc" : "asc") : t("primary");
  };

  const added = () => {
    setAdding(false);
    void load();
    // The tree and the editor's completion list the columns too.
    refresh(table.connectionId);
  };

  return (
    <>
      <div className="bar">
        {tabs}
        <button className="btn sp" disabled={!structure || active?.readOnly || adding} onClick={() => setAdding(true)}>
          {t("Add column")}
        </button>
      </div>
      <TableBanner connectionId={table.connectionId} />
      {adding && <AddColumn table={table} onClose={() => setAdding(false)} onAdded={added} />}
      {error && (
        <div className="note-line">
          <div className="err" role="alert">
            <span className="mono">{errorMessage(t, error)}</span>
            {error.hint && <div>{t(error.hint)}</div>}
          </div>
        </div>
      )}
      {!structure ? (
        <div className="state" role="status">
          {!error && <Art className="wait" svg={walker(theme)} height={56} />}
        </div>
      ) : (
        <div className="data grid">
          <table>
            <thead>
              <tr>
                <th>{t("column")}</th>
                <th>{t("type")}</th>
                <th>{t("nullable")}</th>
                <th>{t("default")}</th>
                <th>{t("Key")}</th>
              </tr>
            </thead>
            <tbody>
              {structure.columns.map((column) => (
                <tr key={column.name}>
                  <td>{column.name}</td>
                  <td>{column.dataType}</td>
                  <td>{t(column.nullable ? "yes" : "no")}</td>
                  <td>{column.default}</td>
                  <td>
                    {column.primary && <span className="chip on">{role(column.name)}</span>}
                    {column.unique && <span className="chip">{t("unique")}</span>}
                    {column.references.map((target) => <span key={target} className="chip">→ {target}</span>)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <div className="bar"><b>{t("Indexes")}</b></div>
          {structure.indexes.length === 0 ? (
            <div className="note-line mu">{t("No indexes")}</div>
          ) : (
            <table>
              <thead>
                <tr>
                  <th>{t("Name")}</th>
                  <th>{t("columns")}</th>
                  <th>{t("unique")}</th>
                </tr>
              </thead>
              <tbody>
                {structure.indexes.map((index) => (
                  <tr key={index.name}>
                    <td>{index.name}</td>
                    <td>{index.columns.join(", ")}</td>
                    <td>{t(index.unique ? "yes" : "no")}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      )}
    </>
  );
}
