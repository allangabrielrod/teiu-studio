import { useState, type FormEvent } from "react";
import { Modal } from "../../app/Modal";
import { useApp, useT } from "../../app/store";
import { api, type Library, type SavedQuery } from "../../ipc";
import { findText, noQuery } from "../documents/find";
import { useDocuments } from "../documents/store";
import { useSaved } from "./saved";

/** Saves the query of an editor tab, or the MongoDB find that is shown. */
export function SaveDialog() {
  const tab = useApp((s) => s.tabs.find((t) => t.id === s.saving));
  const askSave = useApp((s) => s.askSave);
  const saveTab = useApp((s) => s.saveTab);
  const find = useDocuments((s) => (s.saving ? s.selected : null));
  if (find) {
    return (
      <Loading
        key="find"
        sql={findText(find.database, find.name, find.query ?? noQuery)}
        savedId={find.savedId}
        close={() => useDocuments.getState().setSaving(false)}
        save={saveFind}
      />
    );
  }
  return tab ? <Loading key={tab.id} sql={tab.sql} savedId={tab.savedId} close={() => askSave(false)} save={(q) => void saveTab(q)} /> : null;
}

async function saveFind(query: SavedQuery) {
  try {
    const { id } = await api.saveQuery(query);
    useDocuments.getState().saved(id);
    useApp.getState().savedChanged();
    useApp.getState().notify("Query saved");
  } catch (error) {
    useApp.getState().notifyError(error);
  }
}

interface Props {
  sql: string;
  savedId?: string;
  close(): void;
  save(query: SavedQuery): void;
}

/** The form starts from what is stored, so it waits for it. */
function Loading(props: Props) {
  const library = useSaved();
  return library ? <Form {...props} library={library} /> : null;
}

function Form({ sql, savedId, close, save, library }: Props & { library: Library }) {
  const t = useT();
  const { connections, activeId } = useApp();
  const old = library.queries.find((q) => q.id === savedId);
  const [name, setName] = useState(old?.name ?? "");
  const [folder, setFolder] = useState(old?.folder ?? "");
  const [connectionId, setConnectionId] = useState(old?.connectionId ?? activeId ?? "");
  const deleted = old?.connectionId && !connections.some((c) => c.id === old.connectionId);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!name.trim()) return;
    save({
      id: savedId ?? "",
      name,
      folder,
      connectionId,
      connectionName: connections.find((c) => c.id === connectionId)?.name ?? old?.connectionName ?? "",
      sql,
      favorite: old?.favorite ?? false,
      lastRunAt: old?.lastRunAt ?? null,
    });
  };

  return (
    <Modal label={t("Save query")} onClose={() => close()} width={440}>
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
          <button type="button" className="btn" onClick={() => close()}>{t("Cancel")}</button>
          <button type="submit" className="btn pri" disabled={!name.trim()}>{t("Save")}</button>
        </div>
      </form>
    </Modal>
  );
}
