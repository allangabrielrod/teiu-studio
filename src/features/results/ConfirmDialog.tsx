import { useState } from "react";
import { Modal } from "../../app/Modal";
import { useActive, useApp, useDatabaseName, useT } from "../../app/store";
import type { Risk } from "../../ipc";

const sentences: Record<Risk["kind"], string> = {
  delete: "Deletes data from {0}.",
  deleteAll: "Deletes every row in {0}.",
  updateAll: "Changes every row in {0}.",
  truncate: "Empties {0}.",
  drop: "Removes {0}.",
  mergeDelete: "Deletes the rows of {0} that the MERGE matches.",
  rewrite: "Rewrites a column of {0}, which can lose its values.",
  replace: "Replaces the rows of {0} that have the same key.",
  overwrite: "Replaces what {0} holds.",
  unknown: "This script could not be analyzed and may destroy data.",
};

interface Props {
  sql: string;
  risks: Risk[];
  more?: number;
  note?: string;
  /** English keys, when what is confirmed is not a statement being run. */
  title?: string;
  action?: string;
  onConfirm(): void;
  onCancel(): void;
}

export function ConfirmDialog({ sql, risks, more = 0, note, title = "Run this statement?", action = "Run anyway", onConfirm, onCancel }: Props) {
  const t = useT();
  const language = useApp((s) => s.language);
  const active = useActive();
  const database = useDatabaseName();
  const [typed, setTyped] = useState("");
  if (!active) return null;
  const production = active.environment === "production";
  return (
    <Modal label={t(title)} onClose={onCancel}>
      <h2>{t(title)}</h2>
      {risks.map((risk, i) => (
        <div key={i}>
          {t(sentences[risk.kind], risk.object ?? "—")}
          {risk.rows !== null && ` ${t("About {0} rows.", risk.rows.toLocaleString(language))}`}
        </div>
      ))}
      {note && <div>{note}</div>}
      {more > 0 && <div>{t("And {0} more destructive statements.", more)}</div>}
      <div>{t("Database")}: <b>{database}</b> · {active.name}</div>
      <pre className="mono" style={{ margin: 0, maxHeight: 160, overflow: "auto", border: "1px solid var(--border)", borderRadius: 8, padding: "8px 14px" }}>{sql}</pre>
      {production && (
        <label className="field">
          {t("Type {0} to continue", active.name)}
          <input value={typed} onChange={(e) => setTyped(e.target.value)} autoFocus />
        </label>
      )}
      <div className="acts">
        <button className="btn" onClick={onCancel} autoFocus={!production}>{t("Cancel")}</button>
        <button className="btn bad" disabled={production && typed !== active.name} onClick={onConfirm}>{t(action)}</button>
      </div>
    </Modal>
  );
}
