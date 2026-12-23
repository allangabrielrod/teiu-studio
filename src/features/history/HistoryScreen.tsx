import { useState } from "react";
import { Modal } from "../../app/Modal";
import { useApp, useT } from "../../app/store";
import { filterHistory, useHistory } from "./history";
import { HistoryTable, NoHistory } from "./HistoryTable";

export function HistoryScreen() {
  const t = useT();
  const { connections, clearHistory } = useApp();
  const entries = useHistory();
  const [text, setText] = useState("");
  const [picked, setPicked] = useState("");
  const [asking, setAsking] = useState(false);

  // Connections that have history, including deleted ones.
  const names = new Map(
    entries?.map((e) => [e.connectionId, connections.find((c) => c.id === e.connectionId)?.name ?? e.connectionName]),
  );
  const connectionId = names.has(picked) ? picked : "";
  const found = filterHistory(entries ?? [], text, connectionId);

  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        <div className="bar">
          <input aria-label={t("Search history")} placeholder={t("Search history")} value={text} onChange={(e) => setText(e.target.value)} style={{ width: 320 }} />
          <select aria-label={t("Connection")} value={connectionId} onChange={(e) => setPicked(e.target.value)}>
            <option value="">{t("All connections")}</option>
            {[...names].map(([id, name]) => <option key={id} value={id}>{name}</option>)}
          </select>
          <button className="btn bad sp" onClick={() => setAsking(true)}>{t("Clear history")}</button>
        </div>
        {entries &&
          (entries.length === 0 ? (
            <NoHistory />
          ) : found.length === 0 ? (
            <div className="state"><span className="mu">{t("No matching queries")}</span></div>
          ) : (
            <HistoryTable entries={found} withConnection />
          ))}
      </section>
      {asking && (
        <Modal label={t("Clear history")} onClose={() => setAsking(false)}>
          <h2>{t("Clear query history?")}</h2>
          <div>{t("Saved queries stay. This cannot be undone.")}</div>
          <div className="acts">
            <button className="btn" autoFocus onClick={() => setAsking(false)}>{t("Cancel")}</button>
            <button className="btn bad" onClick={() => { setAsking(false); void clearHistory(); }}>{t("Clear history")}</button>
          </div>
        </Modal>
      )}
    </main>
  );
}
