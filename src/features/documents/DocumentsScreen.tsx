import { useEffect, useRef, useState } from "react";
import { errorMessage } from "../../app/errors";
import { Modal } from "../../app/Modal";
import { useActive, useApp, useT } from "../../app/store";
import { api, toDbError, type DbError, type DocumentPage, type Profile, type ShownDocument } from "../../ipc";
import { usePreferences } from "../settings/preferences";
import { useDocuments, type OpenCollection } from "./store";
import { cell, Fields, read } from "./values";

const PAGE = 50;
const views = ["Tree", "JSON", "Table"] as const;
type View = (typeof views)[number];

export function DocumentsScreen() {
  const t = useT();
  const active = useActive();
  const selected = useDocuments((s) => s.selected);
  const connected = useApp((s) => !!(active && s.connected[active.id]));
  const writable = useApp((s) => !!(active && s.writable[active.id]));
  const setWritable = useApp((s) => s.setWritable);
  const shown = connected && selected && selected.connectionId === active?.id ? selected : null;
  const production = active?.environment === "production";
  const canWrite = !!active && !active.readOnly && (!production || writable);
  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        {production && !active.readOnly && (
          <div className="banner">
            <b>{t("Production")}</b>
            <span className="mu">{t(writable ? "Writing is enabled for this session." : "Read-only until you enable writing.")}</span>
            <button className="btn sp" style={{ height: 28 }} disabled={!connected} onClick={() => void setWritable(!writable)}>
              {t(writable ? "Back to read-only" : "Enable writing")}
            </button>
          </div>
        )}
        {shown ? (
          // A new key forgets the filter and what was found.
          <Collection key={JSON.stringify(shown)} profile={active!} collection={shown} canWrite={canWrite && !shown.view} />
        ) : (
          <div className="state"><span className="mu">{t(connected ? "Choose a collection in the object browser." : "Not connected")}</span></div>
        )}
      </section>
    </main>
  );
}

/** `original` is absent for a new document. */
interface Draft { original?: string; text: string }

function Collection({ profile, collection, canWrite }: { profile: Profile; collection: OpenCollection; canWrite: boolean }) {
  const t = useT();
  const [filter, setFilter] = useState("");
  /** The filter and page that are shown, which the box may have moved past. */
  const [query, setQuery] = useState({ filter: "", skip: 0 });
  const [page, setPage] = useState<DocumentPage | null>(null);
  const [error, setError] = useState<DbError | null>(null);
  const [view, setView] = useState<View>("Tree");
  const [draft, setDraft] = useState<Draft | null>(null);
  /** Only the answer to the last find is shown. */
  const latest = useRef(0);
  const id = profile.id;
  const target = { database: collection.database, name: collection.name };

  useEffect(() => {
    const number = ++latest.current;
    setError(null);
    api.findDocuments(id, target, query.filter, query.skip, PAGE, usePreferences.getState().values.queryTimeout).then(
      (found) => number === latest.current && setPage(found),
      (e) => {
        if (number !== latest.current) return;
        setPage(null);
        setError(toDbError(e));
      },
    );
    // `target` is fixed for as long as this component lives.
  }, [id, query]);

  const find = () => setQuery({ filter, skip: 0 });
  const again = () => setQuery((q) => ({ ...q }));
  const count = page?.total;
  const readOnly = canWrite ? undefined : t(collection.view ? "Views are read-only." : "This connection is read-only");

  return (
    <>
      <form className="bar" onSubmit={(e) => { e.preventDefault(); find(); }}>
        <input aria-label={t("Filter")} className="mono" style={{ flex: 1 }} value={filter} onChange={(e) => setFilter(e.target.value)} placeholder='{ "field": "value" }' autoComplete="off" autoCapitalize="off" spellCheck={false} />
        <button type="button" className="btn" disabled={!canWrite} title={readOnly} onClick={() => setDraft({ text: "{\n  \n}" })}>{t("Add document")}</button>
        <button type="submit" className="btn pri">{t("Find")}</button>
      </form>
      <div className="bar">
        <div role="tablist" style={{ display: "contents" }}>
          {views.map((name) => (
            <button type="button" role="tab" key={name} className={`tab ${view === name ? "on" : ""}`} aria-selected={view === name} onClick={() => setView(name)}>{t(name)}</button>
          ))}
        </div>
        <span className="sp mu">
          {collection.database}.{collection.name}
          {count != null && ` · ${count === 1 ? t("1 document") : t("{0} documents", count)}`}
        </span>
        <button type="button" className="btn" disabled={query.skip === 0} onClick={() => setQuery((q) => ({ ...q, skip: Math.max(0, q.skip - PAGE) }))}>{t("Previous")}</button>
        <button type="button" className="btn" disabled={!page || page.documents.length < PAGE} onClick={() => setQuery((q) => ({ ...q, skip: q.skip + PAGE }))}>{t("Next")}</button>
      </div>
      <div style={{ flex: 1, minHeight: 0, overflow: "auto" }}>
        {error && (
          <div role="alert" className="state">
            <b>{errorMessage(t, error)}</b>
            {error.detail && <span className="mu mono">{error.detail}</span>}
          </div>
        )}
        {!error && !page && <div className="state"><span className="mu">…</span></div>}
        {page && page.documents.length === 0 && <div className="state"><span className="mu">{t("No documents match.")}</span></div>}
        {page && page.documents.length > 0 && (
          view === "Table"
            ? <Table documents={page.documents} />
            : (
              <div style={{ padding: 12, display: "flex", flexDirection: "column", gap: 10 }}>
                {page.documents.map((document, i) => (
                  <Card key={i} document={document} raw={view === "JSON"} readOnly={readOnly} onEdit={() => setDraft({ original: document.text, text: document.text })} />
                ))}
              </div>
            )
        )}
      </div>
      {draft && <Editor profile={profile} collection={collection} draft={draft} onClose={() => setDraft(null)} onDone={() => { setDraft(null); again(); }} />}
    </>
  );
}

function Card({ document, raw, readOnly, onEdit }: { document: ShownDocument; raw: boolean; readOnly?: string; onEdit(): void }) {
  const t = useT();
  const fields = raw ? null : read(document.text);
  return (
    <article className="mono" style={{ border: "1px solid var(--border)", borderRadius: 8, background: "var(--bg)", padding: "10px 14px", display: "flex", gap: 12 }}>
      <div style={{ flex: 1, minWidth: 0, lineHeight: "21px", overflowWrap: "anywhere", userSelect: "text" }}>
        {fields ? <Fields fields={fields} /> : <pre className="mono" style={{ margin: 0, whiteSpace: "pre-wrap" }}>{document.text}</pre>}
      </div>
      <button
        type="button" className="btn" disabled={!!readOnly || !document.editable} onClick={onEdit}
        title={readOnly ?? (document.editable ? undefined : t("This document cannot be edited here without changing it."))}
      >
        {t("Edit")}
      </button>
    </article>
  );
}

function Table({ documents }: { documents: ShownDocument[] }) {
  const rows = documents.map((d) => read(d.text) ?? {});
  const columns = [...new Set(rows.flatMap((row) => Object.keys(row)))];
  return (
    <table>
      <thead>
        <tr>{columns.map((column) => <th key={column}>{column}</th>)}</tr>
      </thead>
      <tbody>
        {rows.map((row, i) => (
          <tr key={i}>
            {columns.map((column) => <td key={column} style={{ maxWidth: 320, overflow: "hidden", textOverflow: "ellipsis" }}>{column in row ? cell(row[column]) : ""}</td>)}
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Editor({ profile, collection, draft, onClose, onDone }: { profile: Profile; collection: OpenCollection; draft: Draft; onClose(): void; onDone(): void }) {
  const t = useT();
  const [text, setText] = useState(draft.text);
  const [confirming, setConfirming] = useState(false);
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<DbError | null>(null);
  const target = { database: collection.database, name: collection.name };
  const { original } = draft;
  const production = profile.environment === "production";

  const write = async (send: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await send();
      onDone();
    } catch (e) {
      setError(toDbError(e));
      setBusy(false);
    }
  };
  const save = () =>
    write(() => (original === undefined ? api.insertDocument(profile.id, target, text) : api.replaceDocument(profile.id, target, original, text)));
  const failure = error && (
    <div role="alert" style={{ color: "var(--danger)" }}>
      {errorMessage(t, error)}
      {error.detail && <div className="mono">{error.detail}</div>}
    </div>
  );

  if (confirming && original !== undefined) {
    return (
      <Modal label={t("Delete this document?")} onClose={onClose}>
        <h2>{t("Delete this document?")}</h2>
        <div>{collection.database}.{collection.name} · {profile.name}</div>
        <pre className="mono" style={{ margin: 0, maxHeight: 160, overflow: "auto", border: "1px solid var(--border)", borderRadius: 8, padding: "8px 14px" }}>{original}</pre>
        {production && (
          <label className="field">
            {t("Type {0} to continue", profile.name)}
            <input value={typed} onChange={(e) => setTyped(e.target.value)} autoFocus />
          </label>
        )}
        {failure}
        <div className="acts">
          <button className="btn" onClick={onClose} autoFocus={!production}>{t("Cancel")}</button>
          <button className="btn bad" disabled={busy || (production && typed !== profile.name)} onClick={() => void write(() => api.deleteDocument(profile.id, target, original, true))}>{t("Delete")}</button>
        </div>
      </Modal>
    );
  }

  const title = t(original === undefined ? "New document" : "Edit document");
  return (
    <Modal label={title} onClose={onClose} width={640}>
      <h2>{title}</h2>
      <textarea aria-label={title} className="mono" rows={18} value={text} onChange={(e) => setText(e.target.value)} autoFocus spellCheck={false} autoCapitalize="off" autoCorrect="off" />
      {failure}
      <div className="acts">
        {original !== undefined && <button className="btn bad" style={{ marginRight: "auto" }} onClick={() => { setError(null); setConfirming(true); }}>{t("Delete")}</button>}
        <button className="btn" onClick={onClose}>{t("Cancel")}</button>
        <button className="btn pri" disabled={busy} onClick={() => void save()}>{t("Save")}</button>
      </div>
    </Modal>
  );
}
