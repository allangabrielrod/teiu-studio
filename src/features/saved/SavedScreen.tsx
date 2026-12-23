import { useState, type FormEvent } from "react";
import { Modal } from "../../app/Modal";
import { useApp, useT } from "../../app/store";
import { Preview } from "./Preview";
import { filterSaved, formatLastRun, useSaved } from "./saved";

export function SavedScreen() {
  const t = useT();
  const { connections, language, newTab, show, openSaved, setFavorite } = useApp();
  const library = useSaved();
  const [text, setText] = useState("");
  /** `null` is "All saved". */
  const [folder, setFolder] = useState<string | null>(null);
  const [selectedId, setSelectedId] = useState("");
  const [naming, setNaming] = useState(false);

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
      </aside>
      <main className="main">
        <section className="panel" style={{ flex: 1 }}>
          <div className="bar">
            <input aria-label={t("Search saved queries")} placeholder={t("Search saved queries")} value={text} onChange={(e) => setText(e.target.value)} style={{ width: 320 }} />
            <button className="btn sp" onClick={() => setNaming(true)}>{t("New folder")}</button>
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
            <div className="bar"><b>{t("Preview · {0}", selected.name)}</b></div>
            <Preview text={selected.sql} />
          </section>
        )}
      </main>
      {naming && <NewFolder onClose={() => setNaming(false)} onCreated={setFolder} />}
    </>
  );
}

function NewFolder({ onClose, onCreated }: { onClose(): void; onCreated(name: string): void }) {
  const t = useT();
  const createFolder = useApp((s) => s.createFolder);
  const [name, setName] = useState("");
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const folder = name.trim();
    if (!folder || !(await createFolder(folder))) return;
    onCreated(folder);
    onClose();
  };
  return (
    <Modal label={t("New folder")} onClose={onClose} width={440}>
      <h2>{t("New folder")}</h2>
      <form onSubmit={(e) => void submit(e)} style={{ display: "contents" }}>
        <label className="field">
          {t("Name")}
          <input value={name} onChange={(e) => setName(e.target.value)} autoFocus />
        </label>
        <div className="acts">
          <button type="button" className="btn" onClick={onClose}>{t("Cancel")}</button>
          <button type="submit" className="btn pri" disabled={!name.trim()}>{t("Create")}</button>
        </div>
      </form>
    </Modal>
  );
}
