import { useCallback, useEffect, useRef, useState } from "react";
import { errorMessage } from "../../app/errors";
import { Modal } from "../../app/Modal";
import { useActive, useApp, useDatabaseName, useT } from "../../app/store";
import { api, toDbError, type DbError, type KeyDetails, type KeyInfo, type KeyValue, type Profile } from "../../ipc";
import { ConnectionError } from "../connections/ConnectionError";
import { EditDialog } from "./EditDialog";
import { KeyViews } from "./KeyViews";
import { timeLeft, valueText } from "./format";
import { startingWith, useKeysRequest } from "./request";

export function KeysScreen() {
  const t = useT();
  const active = useActive();
  const database = useDatabaseName();
  const connected = useApp((s) => !!(active && s.connected[active.id]));
  const connecting = useApp((s) => !!active && s.connecting === active.id);
  const connectError = useApp((s) => s.connectError);
  const version = useApp((s) => (active && s.treeVersion[active.id]) || 0);
  const { open, close, show } = useApp();

  if (active && connected) return <Keys key={`${active.id}:${database}:${version}`} profile={active} database={database} />;

  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        <div className="state">
          {!active ? (
            <span className="mu">{t("Not connected")}</span>
          ) : connecting ? (
            <span role="status">{t("Connecting…")}</span>
          ) : connectError ? (
            <>
              <ConnectionError
                title={t("Could not connect to {0}", active.name)}
                error={connectError}
                tunneled={!!active.ssh}
                onTrust={(key) => void useApp.getState().trustHostKey(active.id, key)}
              />
              <div style={{ display: "flex", gap: 8 }}>
                <button className="btn pri" onClick={() => void close(active.id).then(() => open(active.id))}>{t("Retry")}</button>
                <button className="btn" onClick={() => show({ name: "form", id: active.id })}>{t("Edit connection")}</button>
              </div>
            </>
          ) : (
            <>
              <button className="btn pri" onClick={() => void open(active.id)}>{t("Connect")}</button>
              <span className="mu">{t("Not connected")}</span>
            </>
          )}
        </div>
      </section>
    </main>
  );
}

type Dialog = { kind: "delete" } | { kind: "expiry" } | { kind: "edit" } | { kind: "drop"; value: KeyValue; removed: number } | null;

function Keys({ profile, database }: { profile: Profile; database: string }) {
  const t = useT();
  const id = profile.id;
  const writable = useApp((s) => !!s.writable[id]);
  const setWritable = useApp((s) => s.setWritable);
  const production = profile.environment === "production";
  // The server side refuses writes on its own; this only says so beforehand.
  const readOnly = profile.readOnly || (production && !writable);

  const [pattern, setPattern] = useState("*");
  const [keys, setKeys] = useState<KeyInfo[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  /** Why the last search failed. */
  const [failure, setFailure] = useState<DbError | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [details, setDetails] = useState<KeyDetails | null>(null);
  const [dialog, setDialog] = useState<Dialog>(null);
  /** Raised by each search and each key picked, so a late answer is ignored. */
  const search = useRef(0);
  const reading = useRef(0);

  const fail = useCallback((error: unknown) => useApp.getState().notifyError(error), []);

  const load = useCallback(
    async (match: string, from: string | null) => {
      const current = from === null ? ++search.current : search.current;
      setLoading(true);
      setFailure(null);
      try {
        const page = await api.scanKeys(id, match, from);
        if (current !== search.current) return;
        // SCAN may give a key again on a later page.
        setKeys((before) => {
          const known = new Set((from === null ? [] : before).map((k) => k.key));
          return [...(from === null ? [] : before), ...page.keys.filter((k) => !known.has(k.key))];
        });
        setCursor(page.cursor);
      } catch (error) {
        if (current === search.current) setFailure(toDbError(error));
      } finally {
        if (current === search.current) setLoading(false);
      }
    },
    [id],
  );

  const read = useCallback(
    async (key: string) => {
      const current = ++reading.current;
      setSelected(key);
      setDetails(null);
      try {
        const found = await api.readKey(id, key);
        if (current === reading.current) setDetails(found);
      } catch (error) {
        if (current !== reading.current) return;
        setSelected(null);
        fail(error);
      }
    },
    [id, fail],
  );

  const request = useKeysRequest((s) => s.request);
  /** Whether the screen has not searched yet. */
  const first = useRef(true);
  useEffect(() => {
    const mine = request && request.connectionId === id && request.database === database ? request : null;
    if (mine) useKeysRequest.setState({ request: null });
    if (mine?.prefix !== undefined) {
      const match = startingWith(mine.prefix);
      setPattern(match);
      void load(match, null);
    } else if (first.current) void load("*", null);
    if (mine?.key !== undefined) void read(mine.key);
    first.current = false;
  }, [request, id, database, load, read]);

  /** Runs a write and reads the key again. */
  const write = async (action: () => Promise<unknown>, done: string) => {
    setDialog(null);
    const key = selected!;
    try {
      await action();
      useApp.getState().notify(done);
    } catch (error) {
      fail(error);
    }
    await read(key);
  };

  const remove = async () => {
    setDialog(null);
    const key = selected!;
    try {
      await api.deleteKey(id, key, true);
    } catch (error) {
      fail(error);
      return;
    }
    useApp.getState().notify("Key deleted");
    reading.current++;
    setSelected(null);
    setDetails(null);
    setKeys((before) => before.filter((k) => k.key !== key));
  };

  const save = async (value: KeyValue, confirmed: boolean) => {
    const { key, value: old } = details!;
    setDialog(null);
    try {
      const outcome = await api.saveKey(id, key, old, value, confirmed);
      if (outcome.status === "needsConfirmation") {
        setDialog({ kind: "drop", value, removed: outcome.removed });
        return;
      }
      useApp.getState().notify("Value saved");
    } catch (error) {
      fail(error);
    }
    await read(key);
  };

  const uneditable = !details
    ? null
    : details.value.type === "other"
      ? "This key type cannot be shown yet."
      : details.binary
        ? "This value is not text, so it cannot be edited."
        : details.truncated
          ? "Only the start of this value is shown, so it cannot be edited."
          : null;
  const locked = readOnly ? t("This connection is read-only") : undefined;
  const expires = details && timeLeft(details.ttl);

  return (
    <main className="main">
      {production && !profile.readOnly && (
        <div className="panel" style={{ flex: "none" }}>
          <div className="banner" style={{ borderBottom: 0 }}>
            <b>{t("Production")}</b>
            <span className="mu">{t(writable ? "Writing is enabled for this session." : "Read-only until you enable writing.")}</span>
            <button className="btn sp" style={{ height: 28 }} onClick={() => void setWritable(!writable)}>
              {t(writable ? "Back to read-only" : "Enable writing")}
            </button>
          </div>
        </div>
      )}
      <div style={{ display: "flex", gap: 10, flex: 1, minHeight: 0 }}>
        <section className="panel" style={{ width: 320, padding: 8, gap: 2 }}>
          <div style={{ display: "flex", gap: 6, marginBottom: 6 }}><KeyViews /></div>
          <form onSubmit={(e) => { e.preventDefault(); void load(pattern, null); }} style={{ display: "flex", marginBottom: 6 }}>
            <input aria-label={t("Key pattern")} title={t("Key pattern")} value={pattern} onChange={(e) => setPattern(e.target.value)} className="mono key-pattern" autoCapitalize="off" autoComplete="off" spellCheck={false} />
          </form>
          <div className="key-list">
            {keys.map((k) => (
              <button key={k.key} className="key-item mono" aria-pressed={k.key === selected} title={k.key} onClick={() => void read(k.key)}>
                <span>{k.key}</span>
                <span>{k.kind}</span>
              </button>
            ))}
            {loading && <span className="mu" role="status">…</span>}
            {failure && <span role="alert" className="err">{errorMessage(t, failure)}</span>}
            {!loading && !failure && keys.length === 0 && <span className="mu">{t(cursor ? "No key found yet." : "No keys match.")}</span>}
            {!loading && cursor && <button className="btn" onClick={() => void load(pattern, cursor)}>{t("Load more")}</button>}
          </div>
        </section>
        <section className="panel" style={{ flex: 1, minWidth: 0 }}>
          {details ? (
            <>
              <div className="bar">
                <b className="mono key-name" title={details.key}>{details.key}</b>
                <span className="chip">{details.kind}</span>
                <span className="mu">{t("expires:")} {expires ?? t("never")}</span>
                <button className="btn sp" disabled={readOnly} title={locked} onClick={() => setDialog({ kind: "expiry" })}>{t("Change expiry")}</button>
                <button className="btn bad" disabled={readOnly} title={locked} onClick={() => setDialog({ kind: "delete" })}>{t("Delete")}</button>
                <button className="btn pri" disabled={readOnly || !!uneditable} title={locked ?? (uneditable ? t(uneditable) : undefined)} onClick={() => setDialog({ kind: "edit" })}>{t("Edit value")}</button>
              </div>
              {uneditable && <div className="mu" style={{ padding: "8px 16px 0" }}>{t(uneditable)}</div>}
              <pre className="mono key-value">{valueText(details.value)}</pre>
            </>
          ) : (
            <div className="state"><span className="mu">{selected === null ? t("Pick a key to see its value.") : "…"}</span></div>
          )}
        </section>
      </div>
      {dialog?.kind === "delete" && (
        <Confirm
          label={t("Delete key")}
          heading={t("Delete this key?")}
          text={t("The key is removed from {0} right away. This cannot be undone.", profile.name)}
          action={t("Delete key")}
          typed={production ? profile.name : null}
          onConfirm={() => void remove()}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog?.kind === "drop" && (
        <Confirm
          label={t("Remove elements?")}
          heading={t("Remove elements?")}
          text={t("Saving removes {0} elements from this key. This cannot be undone.", dialog.removed)}
          action={t("Save changes")}
          typed={production ? profile.name : null}
          onConfirm={() => void save(dialog.value, true)}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog?.kind === "edit" && details && details.value.type !== "other" && (
        <EditDialog name={details.key} value={details.value} onSave={(value) => void save(value, false)} onClose={() => setDialog(null)} />
      )}
      {dialog?.kind === "expiry" && details && (
        <ExpiryDialog
          ttl={details.ttl}
          onSave={(seconds) => void write(() => api.setKeyExpiry(id, details.key, seconds), "Expiry changed")}
          onClose={() => setDialog(null)}
        />
      )}
    </main>
  );
}

interface ConfirmProps {
  label: string;
  heading: string;
  text: string;
  action: string;
  /** The connection name to type first, in production. */
  typed: string | null;
  onConfirm(): void;
  onClose(): void;
}

function Confirm({ label, heading, text, action, typed, onConfirm, onClose }: ConfirmProps) {
  const t = useT();
  const [name, setName] = useState("");
  return (
    <Modal label={label} onClose={onClose}>
      <h2>{heading}</h2>
      <div>{text}</div>
      {typed !== null && (
        <label className="field">
          {t("Type {0} to continue", typed)}
          <input value={name} onChange={(e) => setName(e.target.value)} autoFocus autoComplete="off" autoCapitalize="off" spellCheck={false} />
        </label>
      )}
      <div className="acts">
        <button className="btn" onClick={onClose}>{t("Cancel")}</button>
        <button className="btn bad" disabled={typed !== null && name !== typed} onClick={onConfirm}>{action}</button>
      </div>
    </Modal>
  );
}

function ExpiryDialog({ ttl, onSave, onClose }: { ttl: number | null; onSave(seconds: number | null): void; onClose(): void }) {
  const t = useT();
  const [seconds, setSeconds] = useState(ttl === null ? "" : String(ttl));
  return (
    <Modal label={t("Change expiry")} onClose={onClose}>
      <h2>{t("Change expiry")}</h2>
      <form className="key-edit" onSubmit={(e) => { e.preventDefault(); onSave(Number(seconds)); }}>
        <label className="field">
          {t("Expires in (seconds)")}
          <input type="number" min={1} max={4294967295} step={1} required value={seconds} onChange={(e) => setSeconds(e.target.value)} autoFocus />
        </label>
        <div className="acts">
          {ttl !== null && <button type="button" className="btn" style={{ marginRight: "auto" }} onClick={() => onSave(null)}>{t("Remove expiry")}</button>}
          <button type="button" className="btn" onClick={onClose}>{t("Cancel")}</button>
          <button type="submit" className="btn pri">{t("Save changes")}</button>
        </div>
      </form>
    </Modal>
  );
}
