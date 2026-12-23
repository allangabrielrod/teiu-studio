import { useState } from "react";
import { Modal } from "../../app/Modal";
import { useActive, useApp, useDatabaseName, useT } from "../../app/store";
import type { Risk } from "../../ipc";
import type { Run } from "./run";

const sentences: Record<Risk["kind"], string> = {
  deleteAll: "Deletes every row in {0}.",
  updateAll: "Changes every row in {0}.",
  truncate: "Empties {0}.",
  drop: "Removes {0}.",
  unknown: "This script could not be analyzed and may destroy data.",
};

export function ConfirmDialog({ run }: { run: Run }) {
  const t = useT();
  const active = useActive();
  const database = useDatabaseName();
  const { run: execute, decline } = useApp();
  const [typed, setTyped] = useState("");
  if (!active) return null;
  const production = active.environment === "production";
  return (
    <Modal label={t("Run this statement?")} onClose={decline}>
      <h2>{t("Run this statement?")}</h2>
      {run.risks.map((risk, i) => (
        <div key={i}>
          {t(sentences[risk.kind], risk.object ?? "—")}
          {risk.rows !== null && ` ${t("About {0} rows.", risk.rows.toLocaleString("en-US"))}`}
        </div>
      ))}
      <div>{t("Database")}: <b>{database}</b> · {active.name}</div>
      <pre className="mono" style={{ margin: 0, maxHeight: 160, overflow: "auto", border: "1px solid var(--border)", borderRadius: 8, padding: "8px 14px" }}>{run.sql}</pre>
      {production && (
        <label className="field">
          {t("Type {0} to continue", active.name)}
          <input value={typed} onChange={(e) => setTyped(e.target.value)} autoFocus />
        </label>
      )}
      <div className="acts">
        <button className="btn" onClick={decline} autoFocus={!production}>{t("Cancel")}</button>
        <button className="btn bad" disabled={production && typed !== active.name} onClick={() => void execute(run.sql, true)}>{t("Run anyway")}</button>
      </div>
    </Modal>
  );
}
