import { useState, type FormEvent } from "react";
import { errorMessage } from "../../app/errors";
import { Modal } from "../../app/Modal";
import { useApp, useT } from "../../app/store";
import { toDbError, type DbError, type McpNewToken } from "../../ipc";
import { useMcp } from "./mcp";

export function AddAssistant({ onClose, onAdded }: { onClose(): void; onAdded(created: McpNewToken): void }) {
  const t = useT();
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<DbError | null>(null);

  const add = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      onAdded(await useMcp.getState().createAssistant(name));
    } catch (failure) {
      setError(toDbError(failure));
      setBusy(false);
    }
  };

  return (
    <Modal label={t("Add assistant")} onClose={onClose}>
      <h2>{t("Add assistant")}</h2>
      <form onSubmit={add} style={{ display: "contents" }}>
        <label className="field">
          {t("Name")}
          <input autoFocus value={name} maxLength={80} onChange={(e) => setName(e.target.value)} />
        </label>
        <span className="mu">{t("It starts with no access to any database.")}</span>
        {error && <div className="err" role="alert">{errorMessage(t, error)}</div>}
        <div className="acts">
          <button type="button" className="btn" onClick={onClose}>{t("Cancel")}</button>
          <button className="btn pri" disabled={busy || !name.trim()}>{t("Add assistant")}</button>
        </div>
      </form>
    </Modal>
  );
}

/** Letting an assistant change production takes typing the connection's name. */
export function ConfirmProduction({ assistant, connection, writes, removes, onConfirm, onClose }: {
  assistant: string;
  connection: string;
  /** Some tool will change data without asking. */
  writes: boolean;
  /** Removing data will not be asked about either. */
  removes: boolean;
  onConfirm(): void;
  onClose(): void;
}) {
  const t = useT();
  const [typed, setTyped] = useState("");
  const confirm = (event: FormEvent) => {
    event.preventDefault();
    if (typed === connection) onConfirm();
  };

  return (
    <Modal label={t("Let {0} change {1}?", assistant, connection)} onClose={onClose}>
      <h2>{t("Let {0} change {1}?", assistant, connection)}</h2>
      <div>{writes ? t("It will change production data without asking you.") : t("It will be able to change production data.")}</div>
      {removes && <div className="err">{t("It will also delete, drop and truncate without asking. Without a backup, this cannot be undone.")}</div>}
      <form onSubmit={confirm} style={{ display: "contents" }}>
        <label className="field">
          {t("Type {0} to confirm.", connection)}
          <input autoFocus value={typed} onChange={(e) => setTyped(e.target.value)} />
        </label>
        <div className="acts">
          <button type="button" className="btn" onClick={onClose}>{t("Cancel")}</button>
          <button className="btn bad" disabled={typed !== connection}>{t("Allow")}</button>
        </div>
      </form>
    </Modal>
  );
}

/** The only time a token is on screen: closing it drops the last copy the app has. */
export function NewConfig({ created, onClose }: { created: McpNewToken; onClose(): void }) {
  const t = useT();
  const copy = () =>
    navigator.clipboard.writeText(created.config).then(
      () => useApp.getState().notify("Configuration copied."),
      () => useApp.getState().notify("Could not copy. Select the text and copy it."),
    );
  return (
    <Modal label={t("Configuration for {0}", created.assistant.name)} onClose={onClose} width={640}>
      <h2>{t("Configuration for {0}", created.assistant.name)}</h2>
      <div>{t("Add it to the assistant's list of MCP servers. The token in it is shown only this once.")}</div>
      <pre className="mono snippet">{created.config}</pre>
      <div className="acts">
        <button className="btn" onClick={onClose}>{t("Done")}</button>
        <button className="btn pri" autoFocus onClick={() => void copy()}>{t("Copy config")}</button>
      </div>
    </Modal>
  );
}

export function Confirm({ title, text, action, danger, onConfirm, onClose }: { title: string; text: string; action: string; danger?: boolean; onConfirm(): void; onClose(): void }) {
  const t = useT();
  return (
    <Modal label={title} onClose={onClose}>
      <h2>{title}</h2>
      <div>{text}</div>
      <div className="acts">
        <button className="btn" autoFocus onClick={onClose}>{t("Cancel")}</button>
        <button className={danger ? "btn bad" : "btn pri"} onClick={onConfirm}>{action}</button>
      </div>
    </Modal>
  );
}
