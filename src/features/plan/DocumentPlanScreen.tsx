/** The planner of a MongoDB connection: it explains the find of the documents screen. */
import { useMemo, useState } from "react";
import { useActive, useApp, useT } from "../../app/store";
import { api, toDbError, type DbError } from "../../ipc";
import { findText, noQuery } from "../documents/find";
import { useDocuments, type OpenCollection } from "../documents/store";
import { Failure, Waiting } from "../results/ResultsPanel";
import { usePreferences } from "../settings/preferences";
import { parseDocumentPlan, suggestKeys, type Explained } from "./documentPlan";
import { Steps } from "./Steps";

export function DocumentPlanScreen() {
  const t = useT();
  const active = useActive();
  const connected = useApp((s) => !!(active && s.connected[active.id]));
  const open = useApp((s) => s.open);
  const selected = useDocuments((s) => s.selected);
  const shown = selected && selected.connectionId === active?.id ? selected : null;
  return (
    <main className="main">
      {connected && shown ? (
        <Explain key={JSON.stringify([shown.seq, shown.query])} id={active!.id} collection={shown} />
      ) : (
        <section className="panel" style={{ flex: 1 }}>
          <div className="state">
            {!connected && active && <button className="btn pri" onClick={() => void open(active.id)}>{t("Connect")}</button>}
            <span className="mu">{t(connected ? "Choose a collection in the object browser." : "Not connected")}</span>
          </div>
        </section>
      )}
    </main>
  );
}

function Explain({ id, collection }: { id: string; collection: OpenCollection }) {
  const t = useT();
  const language = useApp((s) => s.language);
  const show = useApp((s) => s.show);
  const query = collection.query ?? noQuery;
  const [explained, setExplained] = useState<Explained | null>(null);
  const [error, setError] = useState<DbError | null>(null);
  const [startedAt, setStartedAt] = useState<number | null>(null);
  const plan = useMemo(
    () => explained && parseDocumentPlan(explained, suggestKeys(query.filter, query.sort), t),
    [explained, language],
  );

  const run = async () => {
    setError(null);
    setExplained(null);
    setStartedAt(performance.now());
    try {
      const target = { database: collection.database, name: collection.name };
      setExplained((await api.explainDocuments(id, target, query, usePreferences.getState().values.queryTimeout)) as Explained);
    } catch (failure) {
      setError(toDbError(failure));
    }
    setStartedAt(null);
    useApp.getState().historyChanged();
  };

  return (
    <>
      <section className="panel" style={{ flex: "none" }}>
        <div className="bar">
          <b>{t("Query plan · {0}", `${collection.database}.${collection.name}`)}</b>
          {plan && <span className="chip sp">{t("{0} ms total", plan.totalMs.toFixed(1))}</span>}
          <button className={`btn ${plan ? "" : "sp"}`} onClick={() => show({ name: "workspace" })}>{t("Back to query")}</button>
          <button className="btn pri" disabled={startedAt !== null} onClick={() => void run()}>{t("Explain")}</button>
        </div>
        {plan && (
          <div className="mu" style={{ padding: "0 12px 10px" }}>
            {t("Returned: {0} · keys examined: {1} · documents examined: {2}", plan.returned, plan.keys, plan.documents)}
          </div>
        )}
      </section>
      {plan ? (
        <Steps plan={plan} hint="Create it in the Structure view of the collection." />
      ) : (
        <section className="panel" style={{ flex: 1 }}>
          {startedAt !== null ? (
            <Waiting label={t("Running…")} />
          ) : error ? (
            <Failure error={error} />
          ) : (
            <div className="state">
              <pre className="mono" style={{ margin: 0, maxWidth: "100%", maxHeight: 200, overflow: "auto", textAlign: "left", border: "1px solid var(--border)", borderRadius: 8, padding: "8px 14px" }}>
                {findText(collection.database, collection.name, query)}
              </pre>
              <span className="mu">{t("Explaining runs the find to measure it. It writes nothing.")}</span>
            </div>
          )}
        </section>
      )}
    </>
  );
}
