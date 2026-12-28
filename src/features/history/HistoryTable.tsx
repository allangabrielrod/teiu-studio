import { useApp, useT } from "../../app/store";
import type { HistoryEntry } from "../../ipc";
import { formatWhen } from "./history";

/** How much of a query a row carries; the rest would be cut off anyway. */
const PREVIEW_CHARS = 300;

export function NoHistory() {
  const t = useT();
  return (
    <div className="state">
      <b>{t("No history yet")}</b>
      <span className="mu">{t("Queries you run will show up here.")}</span>
    </div>
  );
}

export function HistoryTable({ entries, withConnection = false }: { entries: HistoryEntry[]; withConnection?: boolean }) {
  const t = useT();
  const { connections, language, openQuery } = useApp();
  const now = Date.now();
  return (
    <div className="history">
      <table>
        <thead>
          <tr>
            <th>{t("query")}</th>
            {withConnection && <th>{t("connection")}</th>}
            <th>{t("when")}</th>
            <th>{t("duration")}</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {entries.map((e) => (
            <tr key={e.id}>
              <td className="query" title={e.sql.slice(0, PREVIEW_CHARS)}>{e.sql.slice(0, PREVIEW_CHARS)}</td>
              {withConnection && <td>{connections.find((c) => c.id === e.connectionId)?.name ?? e.connectionName}</td>}
              <td>{formatWhen(e.startedAt, now, language, t("yesterday"))}</td>
              <td>{e.durationMs} ms</td>
              <td>
                <button className="link" onClick={() => void openQuery(e.sql, e.connectionId)}>{t("Open")}</button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
