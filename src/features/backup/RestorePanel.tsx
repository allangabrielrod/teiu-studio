import { useState } from "react";
import { useActive, useApp, useT } from "../../app/store";
import { Modal } from "../../app/Modal";
import { engineOf } from "../../app/engines";
import { newDatabaseName, useBackup, type Picked } from "./backup";

const full = {
  note: "What the backup holds replaces it in {0}, in one transaction. Objects created after the backup are kept.",
  warning: "The data in {0} is replaced with the data in the backup. This cannot be undone.",
};

/** MySQL cannot undo a change to a table, so only rows are restored as one. */
const tables = "Each table in the backup is dropped and created again in {0}. Objects created after the backup are kept. MySQL cannot undo this: if the restore fails, {0} is left partly restored.";

/** MongoDB restores one collection after another, in no transaction. */
const collections = {
  note: "Each collection in the backup is dropped and restored again in {0}. Collections created after the backup are kept. This cannot be undone: if the restore fails, {0} is left partly restored.",
  warning: "The documents in {0} are replaced with the documents in the backup. This cannot be undone.",
};

/** What restoring over a database does, by what the backup holds. */
const effects = {
  full,
  schema: {
    note: full.note,
    warning: "The tables in the backup are created again in {0}, empty. Their data is lost. This cannot be undone.",
  },
  data: {
    note: "The rows are added to {0}, in one transaction. If one already exists, nothing changes.",
    warning: "The rows of the backup are written into {0}. This cannot be undone.",
  },
};

/** SQL Server restores all of a backup under another name, then swaps them. */
const swapped = {
  note: "All of {0} is replaced with the backup, also what was created after it. It is restored under another name first, so {0} stays as it is if that fails. The server needs disk space for both.",
  warning: "All of {0} is replaced with the backup, and its open sessions are closed. This cannot be undone.",
};

export function RestorePanel({ picked, databases }: { picked: Picked; databases: string[] }) {
  const t = useT();
  const active = useActive()!;
  const connected = useApp((s) => !!s.connected[active.id]);
  const writable = useApp((s) => !!s.writable[active.id]);
  const running = useBackup((s) => s.running);
  /** Rows need tables that a new database does not have. */
  const dataOnly = picked.contents === "data";
  const [replace, setReplace] = useState(dataOnly);
  const [password, setPassword] = useState("");
  const [confirming, setConfirming] = useState(false);
  const locked = active.environment === "production" && !writable;
  const blocked = active.readOnly || locked;
  const unsigned = picked.encrypted && !password;
  /** Why **Start restore** is off, said beside it. */
  const reason = !connected
    ? "Not connected"
    : active.readOnly
      ? "This connection is read-only. Edit the connection to restore."
      : locked
        ? "Read-only until you enable writing."
        : unsigned
          ? "Type the backup password to restore."
          : null;
  const copy = newDatabaseName(picked.database, databases);
  const encryption = picked.encrypted ? password : null;
  const engine = engineOf(active).id;
  const mysql = engine === "mysql";
  const contents = picked.contents ?? "full";
  const documents = !!engineOf(active).documents;
  const { note, warning } = engine === "sqlserver" ? swapped : documents ? collections : { ...effects[contents], note: mysql && contents !== "data" ? tables : effects[contents].note };

  const restore = () => {
    if (replace) setConfirming(true);
    else void useBackup.getState().restore({ kind: "new", database: copy }, encryption);
  };

  return (
    <section className="panel" style={{ flex: "none", border: "2px solid var(--danger)" }} aria-label={t("Restore backup")}>
      <div className="bar">
        <b>{t("Restore backup from {0}", picked.label)}</b>
        <button className="btn sp" onClick={() => useBackup.getState().pick(null)}>{t("Cancel")}</button>
      </div>
      <div className="restore-body">
        <label className="field">
          {t("Restore into")}
          <select value={replace ? "replace" : "new"} onChange={(e) => setReplace(e.target.value === "replace")}>
            <option value="new" disabled={dataOnly}>{t("A new database: {0}", copy)}</option>
            <option value="replace">{dataOnly ? t("Add the rows to {0}", picked.database) : t("Replace {0}", picked.database)}</option>
          </select>
        </label>
        {picked.encrypted && (
          <label className="field">
            {t("Backup password")}
            <input type="password" autoComplete="off" value={password} onChange={(e) => setPassword(e.target.value)} />
          </label>
        )}
        <div className="restore-text mu" style={{ flex: 1, minWidth: 220 }}>
          <span>
          {replace ? t(note, picked.database) : t("A new database leaves your current data untouched.")}
          {mysql && picked.source.kind === "file" && <><br />{t("The statements of the file run with your user's rights. Restore only files you trust.")}</>}
          </span>
        </div>
        {reason && <span className="restore-blocked restore-text" role="status">{t(reason)}</span>}
        {locked && !active.readOnly && connected && (
          <button className="btn" onClick={() => void useApp.getState().setWritable(true)}>{t("Enable writing")}</button>
        )}
        <button className="btn pri" disabled={!connected || blocked || !!running || unsigned} onClick={restore}>
          {t("Start restore")}
        </button>
      </div>
      {confirming && (
        <ReplaceDialog
          database={picked.database}
          warning={warning}
          onCancel={() => setConfirming(false)}
          onConfirm={(typed) => {
            setConfirming(false);
            void useBackup.getState().restore({ kind: "replace", database: picked.database, confirmation: typed }, encryption);
          }}
        />
      )}
    </section>
  );
}

function ReplaceDialog({ database, warning, onConfirm, onCancel }: { database: string; warning: string; onConfirm(typed: string): void; onCancel(): void }) {
  const t = useT();
  const active = useActive()!;
  const [typed, setTyped] = useState("");
  const production = active.environment === "production";
  return (
    <Modal label={t("Replace {0}?", database)} onClose={onCancel}>
      <h2>{t("Replace {0}?", database)}</h2>
      <div>{t(warning, database)}</div>
      {production && (
        <label className="field">
          {t("Type {0} to continue", active.name)}
          <input autoFocus value={typed} onChange={(e) => setTyped(e.target.value)} />
        </label>
      )}
      <div className="acts">
        <button className="btn" onClick={onCancel}>{t("Cancel")}</button>
        <button className="btn bad" disabled={production && typed !== active.name} onClick={() => onConfirm(production ? typed : active.name)}>
          {t("Replace database")}
        </button>
      </div>
    </Modal>
  );
}
