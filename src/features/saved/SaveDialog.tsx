import { useState, type FormEvent } from "react";
import { Modal } from "../../app/Modal";
import { useApp, useT, type Tab } from "../../app/store";
import type { Library } from "../../ipc";
import { useSaved } from "./saved";

export function SaveDialog() {
  const tab = useApp((s) => s.tabs.find((t) => t.id === s.saving));
  return tab ? <Loading key={tab.id} tab={tab} /> : null;
}

/** The form starts from what is stored, so it waits for it. */
function Loading({ tab }: { tab: Tab }) {
  const library = useSaved();
  return library ? <Form tab={tab} library={library} /> : null;
}

function Form({ tab, library }: { tab: Tab; library: Library }) {
  const t = useT();
  const { connections, activeId, askSave, saveTab } = useApp();
  const old = library.queries.find((q) => q.id === tab.savedId);
  const [name, setName] = useState(old?.name ?? "");
  const [folder, setFolder] = useState(old?.folder ?? "");
  const [connectionId, setConnectionId] = useState(old?.connectionId ?? activeId ?? "");
  const deleted = old?.connectionId && !connections.some((c) => c.id === old.connectionId);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!name.trim()) return;
    void saveTab({
      id: tab.savedId ?? "",
      name,
      folder,
      connectionId,
      connectionName: connections.find((c) => c.id === connectionId)?.name ?? old?.connectionName ?? "",
      sql: tab.sql,
      favorite: old?.favorite ?? false,
      lastRunAt: old?.lastRunAt ?? null,
    });
  };

  return (
    <Modal label={t("Save query")} onClose={() => askSave(false)} width={440}>
      <h2>{t("Save query")}</h2>
      <form onSubmit={submit} style={{ display: "contents" }}>
        <label className="field">
          {t("Name")}
          <input name="name" value={name} onChange={(e) => setName(e.target.value)} autoFocus />
        </label>
        <label className="field">
          {t("Folder")}
          <select name="folder" value={folder} onChange={(e) => setFolder(e.target.value)}>
            <option value="">{t("No folder")}</option>
            {library.folders.map((f) => <option key={f} value={f}>{f}</option>)}
          </select>
        </label>
        <label className="field">
          {t("Connection")}
          <select name="connection" value={connectionId} onChange={(e) => setConnectionId(e.target.value)}>
            <option value="">{t("No connection")}</option>
            {deleted && <option value={old.connectionId}>{old.connectionName}</option>}
            {connections.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
          </select>
        </label>
        <div className="acts">
          <button type="button" className="btn" onClick={() => askSave(false)}>{t("Cancel")}</button>
          <button type="submit" className="btn pri" disabled={!name.trim()}>{t("Save")}</button>
        </div>
      </form>
    </Modal>
  );
}
