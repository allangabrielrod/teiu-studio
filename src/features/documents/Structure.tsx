/** The fields of a sample of a collection, and its indexes. */
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { errorDetail, errorMessage } from "../../app/errors";
import { Modal } from "../../app/Modal";
import { useT } from "../../app/store";
import { api, toDbError, type CollectionRef, type CollectionStructure, type DbError, type Profile } from "../../ipc";
import { usePreferences } from "../settings/preferences";
import { useUnsaved } from "../update/unsaved";

export function Structure({ profile, collection, canWrite, readOnly }: { profile: Profile; collection: CollectionRef; canWrite: boolean; readOnly?: string }) {
  const t = useT();
  const [structure, setStructure] = useState<CollectionStructure | null>(null);
  const [error, setError] = useState<DbError | null>(null);
  const [keys, setKeys] = useState("");
  const [unique, setUnique] = useState(false);
  const [dropping, setDropping] = useState<string | null>(null);
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const latest = useRef(0);
  useUnsaved(keys.trim() !== "");
  const production = profile.environment === "production";

  const load = useCallback(async () => {
    const number = ++latest.current;
    try {
      const loaded = await api.collectionStructure(profile.id, collection, usePreferences.getState().values.queryTimeout);
      if (number === latest.current) setStructure(loaded);
    } catch (failure) {
      if (number === latest.current) setError(toDbError(failure));
    }
    // The view is remounted for another collection.
  }, []);
  useEffect(() => void load(), [load]);

  const change = async (send: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await send();
      setKeys("");
      await load();
    } catch (failure) {
      setError(toDbError(failure));
    }
    setBusy(false);
  };
  const create = (event: FormEvent) => {
    event.preventDefault();
    void change(() => api.createIndex(profile.id, collection, keys, unique));
  };
  const drop = (name: string) => {
    setDropping(null);
    void change(() => api.dropIndex(profile.id, collection, name, true));
  };

  return (
    <div className="data grid" style={{ overflow: "auto" }}>
      {error && (
        <div role="alert" className="err">
          {errorMessage(t, error)}
          {error.detail && <div className="mono">{errorDetail(t, error)}</div>}
        </div>
      )}
      {!structure ? (
        !error && <div className="state"><span className="mu">…</span></div>
      ) : (
        <>
          <div className="bar"><b>{t("Fields")}</b><span className="mu">{t("of {0} sampled documents", structure.sampled)}</span></div>
          <table>
            <thead><tr><th>{t("field")}</th><th>{t("type")}</th><th>{t("in documents")}</th></tr></thead>
            <tbody>
              {structure.fields.map((field) => (
                <tr key={field.path}>
                  <td className="mono">{field.path}</td>
                  <td>{field.types.join(", ")}</td>
                  <td>{Math.round((field.count / structure.sampled) * 100)}%</td>
                </tr>
              ))}
            </tbody>
          </table>
          <div className="bar"><b>{t("Indexes")}</b></div>
          {structure.indexes.length === 0 ? (
            <div className="note-line mu">{t("No indexes")}</div>
          ) : (
            <table>
              <thead><tr><th>{t("Name")}</th><th>{t("Keys")}</th><th>{t("unique")}</th><th>{t("Options")}</th><th /></tr></thead>
              <tbody>
                {structure.indexes.map((index) => (
                  <tr key={index.name}>
                    <td>{index.name}</td>
                    <td className="mono">{index.keys}</td>
                    <td>{t(index.unique ? "yes" : "no")}</td>
                    <td className="mono">{index.options}</td>
                    <td>
                      <button
                        className="btn bad row-btn" title={readOnly}
                        disabled={!canWrite || busy || index.name === "_id_"}
                        onClick={() => { setTyped(""); setDropping(index.name); }}
                      >
                        {t("Drop")}
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <form className="bar" onSubmit={create}>
            <input aria-label={t("Index keys")} className="mono" style={{ flex: 1 }} value={keys} onChange={(e) => setKeys(e.target.value)} placeholder='{ "field": 1 }' spellCheck={false} autoCapitalize="off" autoComplete="off" />
            <label className="check">
              <input type="checkbox" checked={unique} onChange={(e) => setUnique(e.target.checked)} />
              {t("unique")}
            </label>
            <button type="submit" className="btn" title={readOnly} disabled={!canWrite || busy || !keys.trim()}>{t("Create index")}</button>
          </form>
        </>
      )}
      {dropping !== null && (
        <Modal label={t("Drop the index {0}?", dropping)} onClose={() => setDropping(null)}>
          <h2>{t("Drop the index {0}?", dropping)}</h2>
          <div>{collection.database}.{collection.name} · {profile.name}</div>
          <div>{t("Queries that used it may become slow.")}</div>
          {production && (
            <label className="field">
              {t("Type {0} to continue", profile.name)}
              <input value={typed} onChange={(e) => setTyped(e.target.value)} autoFocus />
            </label>
          )}
          <div className="acts">
            <button className="btn" onClick={() => setDropping(null)} autoFocus={!production}>{t("Cancel")}</button>
            <button className="btn bad" disabled={production && typed !== profile.name} onClick={() => drop(dropping)}>{t("Drop")}</button>
          </div>
        </Modal>
      )}
    </div>
  );
}
