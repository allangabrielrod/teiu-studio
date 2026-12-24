import { useState, type FormEvent } from "react";
import { Modal } from "../../app/Modal";
import { useApp, useT } from "../../app/store";
import type { SavedQuery } from "../../ipc";
import { Preview } from "./Preview";
import { filterSaved, formatLastRun, useSaved } from "./saved";

export function SavedScreen() {
  const t = useT();
  const {
    connections, language, newTab, show, openSaved, setFavorite,
    createFolder, renameSaved, deleteSaved, renameFolder, deleteFolder,
  } = useApp();
  const library = useSaved();
  const [text, setText] = useState("");
  /** `null` is "All saved". */
  const [folder, setFolder] = useState<string | null>(null);
  const [selectedId, setSelectedId] = useState("");
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const close = () => setDialog(null);

  const queries = library?.queries ?? [];
  const found = filterSaved(queries, text, folder);
  const selected = found.find((q) => q.id === selectedId) ?? found[0];
  const now = Date.now();

  const item = (key: string | null, label: string, count: number) => (
    <button key={key ?? ""} className={`item ${folder === key ? "on" : ""}`} aria-pressed={folder === key} onClick={() => setFolder(key)}>
      <span>{label}</span>
      <small>{count}</small>
    </button>
  );

  return (
    <>
      <aside className="side">
        <div className="cap">{t("Folders")}</div>
        <div className="folders">
          {item(null, t("All saved"), queries.length)}
          {library?.folders.map((f) => item(f, f, queries.filter((q) => q.folder === f).length))}
        </div>
        {folder !== null && (
          <div className="folder-acts">
            <button className="btn" onClick={() => setDialog({ kind: "renameFolder", folder })}>{t("Rename folder")}</button>
            <button className="btn bad" onClick={() => setDialog({ kind: "deleteFolder", folder })}>{t("Delete folder")}</button>
          </div>
        )}
      </aside>
      <main className="main">
        <section className="panel" style={{ flex: 1 }}>
          <div className="bar">
            <input aria-label={t("Search saved queries")} placeholder={t("Search saved queries")} value={text} onChange={(e) => setText(e.target.value)} style={{ width: 320 }} />
            <button className="btn sp" onClick={() => setDialog({ kind: "newFolder" })}>{t("New folder")}</button>
            <button className="btn pri" onClick={() => { newTab(); show({ name: "workspace" }); }}>{t("New query")}</button>
          </div>
          {library &&
            (found.length === 0 ? (
              <div className="state">
                {queries.length === 0 ? (
                  <>
                    <b>{t("No saved queries yet")}</b>
                    <span className="mu">{t("Press Save in the editor to keep a query here.")}</span>
                  </>
                ) : (
                  <span className="mu">{t("No matching queries")}</span>
                )}
              </div>
            ) : (
              <div className="history">
                <table>
                  <thead>
                    <tr>
                      <th>{t("name")}</th>
                      <th>{t("connection")}</th>
                      <th>{t("folder")}</th>
                      <th>{t("last run")}</th>
                      <th />
                    </tr>
                  </thead>
                  <tbody>
                    {found.map((q) => (
                      <tr key={q.id} className={q.id === selected.id ? "picked" : undefined} onClick={() => setSelectedId(q.id)}>
                        <td className="query">
                          <button
                            className="star"
                            aria-label={t(q.favorite ? "Remove from favorites" : "Add to favorites")}
                            aria-pressed={q.favorite}
                            onClick={() => void setFavorite(q, !q.favorite)}
                          >
                            {q.favorite ? "★" : "☆"}
                          </button>
                          <button className="pick" aria-current={q.id === selected.id}>{q.name}</button>
                        </td>
                        <td>{connections.find((c) => c.id === q.connectionId)?.name ?? q.connectionName}</td>
                        <td>{q.folder}</td>
                        <td>{formatLastRun(q.lastRunAt, now, language, t)}</td>
                        <td>
                          <button className="link" onClick={() => void openSaved(q)}>{t("Open")}</button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ))}
        </section>
        {selected && (
          <section className="panel" style={{ flex: "none" }}>
            <div className="bar">
              <b>{t("Preview · {0}", selected.name)}</b>
              <button className="btn sp" onClick={() => setDialog({ kind: "renameQuery", query: selected })}>{t("Rename")}</button>
              <button className="btn bad" onClick={() => setDialog({ kind: "deleteQuery", query: selected })}>{t("Delete")}</button>
            </div>
            <Preview text={selected.sql} />
          </section>
        )}
      </main>
      {dialog?.kind === "newFolder" && (
        <NameDialog
          title={t("New folder")}
          action={t("Create")}
          onClose={close}
          onSubmit={async (name) => {
            const stored = await createFolder(name);
            if (stored) setFolder(name);
            return stored;
          }}
        />
      )}
      {dialog?.kind === "renameFolder" && (
        <NameDialog
          title={t("Rename folder")}
          action={t("Rename")}
          initial={dialog.folder}
          onClose={close}
          onSubmit={async (name) => {
            const stored = await renameFolder(dialog.folder, name);
            if (stored) setFolder(name);
            return stored;
          }}
        />
      )}
      {dialog?.kind === "renameQuery" && (
        <NameDialog
          title={t("Rename query")}
          action={t("Rename")}
          initial={dialog.query.name}
          onClose={close}
          onSubmit={(name) => renameSaved(dialog.query, name)}
        />
      )}
      {dialog?.kind === "deleteQuery" && (
        <ConfirmDelete
          label={t("Delete query")}
          question={t("Delete {0}?", dialog.query.name)}
          warning={t("This cannot be undone.")}
          onClose={close}
          onConfirm={() => void deleteSaved(dialog.query.id)}
        />
      )}
      {dialog?.kind === "deleteFolder" && (
        <ConfirmDelete
          label={t("Delete folder")}
          question={t("Delete the folder {0}?", dialog.folder)}
          warning={t("Its queries are kept, in no folder.")}
          onClose={close}
          onConfirm={() => {
            setFolder(null);
            void deleteFolder(dialog.folder);
          }}
        />
      )}
    </>
  );
}

type Dialog =
  | { kind: "newFolder" }
  | { kind: "renameFolder" | "deleteFolder"; folder: string }
  | { kind: "renameQuery" | "deleteQuery"; query: SavedQuery };

/** Asks for a name, and stays open while `onSubmit` says it was not stored. */
function NameDialog({ title, action, initial = "", onClose, onSubmit }: {
  title: string;
  action: string;
  initial?: string;
  onClose(): void;
  onSubmit(name: string): Promise<boolean>;
}) {
  const t = useT();
  const [name, setName] = useState(initial);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = name.trim();
    if (trimmed && (await onSubmit(trimmed))) onClose();
  };
  return (
    <Modal label={title} onClose={onClose} width={440}>
      <h2>{title}</h2>
      <form onSubmit={(e) => void submit(e)} style={{ display: "contents" }}>
        <label className="field">
          {t("Name")}
          <input value={name} onChange={(e) => setName(e.target.value)} autoFocus />
        </label>
        <div className="acts">
          <button type="button" className="btn" onClick={onClose}>{t("Cancel")}</button>
          <button type="submit" className="btn pri" disabled={!name.trim()}>{action}</button>
        </div>
      </form>
    </Modal>
  );
}

function ConfirmDelete({ label, question, warning, onClose, onConfirm }: {
  label: string;
  question: string;
  warning: string;
  onClose(): void;
  onConfirm(): void;
}) {
  const t = useT();
  return (
    <Modal label={label} onClose={onClose} width={440}>
      <h2>{question}</h2>
      <div>{warning}</div>
      <div className="acts">
        <button className="btn" autoFocus onClick={onClose}>{t("Cancel")}</button>
        <button className="btn bad" onClick={() => { onClose(); onConfirm(); }}>{label}</button>
      </div>
    </Modal>
  );
}
