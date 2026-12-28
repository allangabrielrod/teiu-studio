import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { errorMessage } from "../../app/errors";
import { Modal } from "../../app/Modal";
import { useActive, useApp, useDatabaseName, useT } from "../../app/store";
import { api, toDbError, type DbError, type KeyDetails, type KeyInfo, type KeyValue, type Profile } from "../../ipc";
import { Code } from "../code/Code";
import { ConnectionError } from "../connections/ConnectionError";
import { commands, isDirty, problem, rowsOf, useKeyDraft, valueOf, type Draft, type Editable } from "./edit";
import { isJson, timeLeft, valueText } from "./format";
import { startingWith, useKeysRequest } from "./request";
import { NewKeyDialog } from "./NewKeyDialog";
import { labels, ValueEditor } from "./ValueEditor";
import { KEY_REFRESH, defaults, usePreferences } from "../settings/preferences";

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
              <div className="row">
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

type Dialog = { kind: "delete" } | { kind: "expiry" } | { kind: "leave"; key: string | null; create?: boolean } | { kind: "new" } | { kind: "drop"; value: KeyValue; removed: number } | null;

/** The narrowest the list and the value beside it may be. */
const LIST_MIN = 220;
const VALUE_MIN = 430;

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
  const owner = `${id}:${database}`;
  const stored = useKeyDraft((s) => s.draft);
  const draft = stored?.owner === owner ? stored : null;
  const setDraft = (next: Draft | null) => useKeyDraft.setState({ draft: next });
  const [selected, setSelected] = useState<string | null>(draft?.details.key ?? null);
  const [details, setDetails] = useState<KeyDetails | null>(draft?.details ?? null);
  const every = usePreferences((s) => s.values.keysRefresh);
  const interval = usePreferences((s) => s.values.keysInterval);
  const width = usePreferences((s) => s.values.keysListWidth);
  const language = useApp((s) => s.language);
  /** When the list was last read. */
  const [updated, setUpdated] = useState<Date | null>(null);
  /** The pattern of the list shown, which the box may no longer hold, and how many pages of it. */
  const listed = useRef({ match: "*", pages: 1 });
  const refreshing = useRef(false);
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
        listed.current = { match, pages: from === null ? 1 : listed.current.pages + 1 };
        setUpdated(new Date());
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

  /** Reads the list, as far as it was loaded, and the key shown again, without blanking them. */
  const refresh = async () => {
    if (refreshing.current) return;
    refreshing.current = true;
    const current = search.current;
    const shown = reading.current;
    const { match, pages } = listed.current;
    try {
      const found: KeyInfo[] = [];
      let from: string | null = null;
      for (let page = 0; page < pages; page++) {
        const next: Awaited<ReturnType<typeof api.scanKeys>> = await api.scanKeys(id, match, from);
        found.push(...next.keys);
        from = next.cursor;
        if (from === null) break;
      }
      if (current !== search.current) return;
      setKeys([...new Map(found.map((k) => [k.key, k])).values()]);
      setCursor(from);
      setFailure(null);
      setUpdated(new Date());
      if (selected !== null && shown === reading.current) {
        try {
          const value = await api.readKey(id, selected);
          if (shown === reading.current) setDetails(value);
        } catch (error) {
          if (shown !== reading.current) return;
          setSelected(null);
          setDetails(null);
          fail(error);
        }
      }
    } catch (error) {
      if (current === search.current) setFailure(toDbError(error));
    } finally {
      refreshing.current = false;
    }
  };

  // It waits while a value is edited, a dialog is open or the window is hidden.
  const tick = useRef(refresh);
  tick.current = refresh;
  const paused = useRef(false);
  paused.current = !!draft || !!dialog || loading;
  useEffect(() => {
    if (!every) return;
    const timer = setInterval(() => void (!paused.current && !document.hidden && tick.current()), every * 1000);
    return () => clearInterval(timer);
  }, [every]);

  /** Shows another key, asking first when that would lose what was typed. */
  const pick = (key: string) => {
    const editing = useKeyDraft.getState().draft;
    if (editing?.owner === owner) {
      if (editing.details.key === key) return;
      if (isDirty(editing)) return setDialog({ kind: "leave", key });
      setDraft(null);
    }
    void read(key);
  };
  const cancel = () => (draft && isDirty(draft) ? setDialog({ kind: "leave", key: null }) : setDraft(null));

  const list = useRef<HTMLElement>(null);
  const setEvery = (seconds: number) => {
    usePreferences.getState().set("keysRefresh", seconds);
    if (seconds) usePreferences.getState().set("keysInterval", seconds);
  };
  const openNew = () => {
    if (draft && isDirty(draft)) return setDialog({ kind: "leave", key: null, create: true });
    setDraft(null);
    setDialog({ kind: "new" });
  };
  const created = async (key: string, kind: string) => {
    setDialog(null);
    useApp.getState().notify("Key created");
    setKeys((before) => [...before.filter((k) => k.key !== key), { key, kind }]);
    await read(key);
    list.current?.querySelector('.key-item[aria-pressed="true"]')?.scrollIntoView?.({ block: "nearest" });
  };
  const resize = (next: number) => {
    const room = (list.current?.parentElement?.getBoundingClientRect().width ?? 0) - VALUE_MIN;
    usePreferences.getState().set("keysListWidth", Math.round(Math.max(LIST_MIN, room > 0 ? Math.min(next, room) : next)));
  };
  const drag = useRef<{ x: number; width: number } | null>(null);
  // Right to left, the list is on the right and grows towards the left.
  const side = () => (document.documentElement.dir === "rtl" ? -1 : 1);
  const dragStart = (e: PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    drag.current = { x: e.clientX, width: list.current!.getBoundingClientRect().width };
    e.currentTarget.setPointerCapture?.(e.pointerId);
  };
  const dragKey = (e: KeyboardEvent) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    resize(width + (e.key === "ArrowRight" ? 16 : -16) * side());
  };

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
    if (mine?.key !== undefined) pick(mine.key);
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
    setDraft(null);
    setSelected(null);
    setDetails(null);
    setKeys((before) => before.filter((k) => k.key !== key));
  };

  const save = async (value: KeyValue, confirmed: boolean) => {
    const { key, value: old } = draft!.details;
    setDialog(null);
    try {
      const outcome = await api.saveKey(id, key, old, value, confirmed);
      if (outcome.status === "needsConfirmation") {
        setDialog({ kind: "drop", value, removed: outcome.removed });
        return;
      }
      useApp.getState().notify("Value saved");
    } catch (error) {
      // What was typed stays.
      fail(error);
      return;
    }
    setDraft(null);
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
  const edit = () => {
    if (readOnly || uneditable || !details) return;
    const value = details.value as Editable;
    setDraft({ owner, details: { ...details, value }, text: value.type === "string" ? value.value : "", rows: rowsOf(value) });
  };
  /** Opens the editor on a new element, after those the key has. */
  const addElement = () => {
    if (readOnly || uneditable || !details) return;
    const value = details.value as Editable;
    const rows = rowsOf(value);
    setDraft({ owner, details: { ...details, value }, text: "", rows: [...rows, { id: rows.length, a: "", b: value.type === "zset" ? "0" : "" }], focus: rows.length });
  };
  const unsaveable = !draft || readOnly || !!problem(draft) || !commands(draft).length;
  const submit = () => void (!unsaveable && save(valueOf(draft!), false));

  return (
    <main className="main">
      {production && !profile.readOnly && (
        <div className="panel" style={{ flex: "none" }}>
          <div className="banner">
            <b>{t("Production")}</b>
            <span className="mu">{t(writable ? "Writing is enabled for this session." : "Read-only until you enable writing.")}</span>
            <button className="btn sp" onClick={() => void setWritable(!writable)}>
              {t(writable ? "Back to read-only" : "Enable writing")}
            </button>
          </div>
        </div>
      )}
      <div className="panels fill keys">
        <section className="panel key-panel" ref={list} style={{ width }}>
          <form onSubmit={(e) => { e.preventDefault(); void load(pattern, null); }} className="row">
            <input aria-label={t("Key pattern")} title={t("Key pattern")} value={pattern} onChange={(e) => setPattern(e.target.value)} className="mono key-pattern" autoCapitalize="off" autoComplete="off" spellCheck={false} />
          </form>
          <button type="button" className="btn pri rnew" disabled={readOnly} title={readOnly ? t("This connection is read-only") : undefined} onClick={openNew}>+ {t("New key")}</button>
          <div className="rtools">
            <button type="button" className={`sw ${every ? "on" : ""}`} role="switch" aria-checked={!!every} aria-label={t("Auto refresh")} title={t("Auto refresh")} onClick={() => setEvery(every ? 0 : interval)}>
              <i />
            </button>
            <span className="rlabel">{t("Auto refresh")}</span>
            <span className="rctl">
              <select aria-label={t("Refresh interval")} value={every || interval} disabled={!every} onChange={(e) => setEvery(Number(e.target.value))}>
                {KEY_REFRESH.filter(Boolean).map((seconds) => <option key={seconds} value={seconds}>{`${seconds} s`}</option>)}
              </select>
              <button type="button" className="btn" disabled={!!draft || loading} aria-label={t("Refresh now")} title={t("Refresh now")} onClick={() => void refresh()}>↻</button>
            </span>
          </div>
          <div className="rstamp">
            <i className={every && !draft ? "live" : ""} />
            <span>{draft ? t("Paused while you edit") : updated ? t("Updated {0}", updated.toLocaleTimeString(language)) : "…"}</span>
          </div>
          <div className="key-list">
            {keys.map((k) => (
              <button key={k.key} className="key-item mono" aria-pressed={k.key === selected} title={k.key} onClick={() => pick(k.key)}>
                <span>{k.key}</span>
                <span>{k.kind}</span>
              </button>
            ))}
            {loading && <span className="mu" role="status">…</span>}
            {failure && <span role="alert" className="err">{errorMessage(t, failure)}</span>}
            {!loading && !failure && keys.length === 0 && <span className="mu">{t(cursor ? "No key found yet." : "No keys match.")}</span>}
            {!loading && cursor && <button className="btn" onClick={() => void load(listed.current.match, cursor)}>{t("Load more")}</button>}
          </div>
        </section>
        <div
          className="vsplit" role="separator" aria-orientation="vertical" aria-label={t("Resize key list")} aria-valuenow={width} tabIndex={0}
          title={t("Drag to resize. Double-click to reset.")}
          onPointerDown={dragStart}
          onPointerMove={(e) => drag.current && resize(drag.current.width + (e.clientX - drag.current.x) * side())}
          onPointerUp={() => (drag.current = null)}
          onDoubleClick={() => resize(defaults.keysListWidth)}
          onKeyDown={dragKey}
        />
        <section className="panel key-detail">
          {details ? (
            <>
              <div className="bar wrap">
                <b className="mono key-name" title={details.key}>{details.key}</b>
                <span className="chip">{details.kind}</span>
                <span className="mu">{t("expires:")} {expires ?? t("never")}</span>
                {draft ? (
                  <>
                    <button className="btn sp" onClick={cancel}>{t("Cancel")}</button>
                    <button className="btn pri" disabled={unsaveable} title={locked} onClick={submit}>{t("Save changes")}</button>
                  </>
                ) : (
                  <>
                    <button className="btn sp" disabled={readOnly} title={locked} onClick={() => setDialog({ kind: "expiry" })}>{t("Change expiry")}</button>
                    <button className="btn bad" disabled={readOnly} title={locked} onClick={() => setDialog({ kind: "delete" })}>{t("Delete")}</button>
                    <button className="btn pri" disabled={readOnly || !!uneditable} title={locked ?? (uneditable ? t(uneditable) : undefined)} onClick={edit}>{t("Edit value")}</button>
                  </>
                )}
              </div>
              {uneditable && <div className="mu panel-note">{t(uneditable)}</div>}
              {draft ? (
                <ValueEditor draft={draft} onChange={setDraft} onSave={submit} onCancel={cancel} />
              ) : (
                <pre className="mono key-value" title={readOnly || uneditable ? undefined : t("Double-click to edit")} onDoubleClick={edit}><Code code={valueText(details.value)} engine={isJson(details.value) ? "json" : "redis"} /></pre>
              )}
              {!draft && !uneditable && details.value.type !== "string" && details.value.type !== "other" && (
                <div className="radd">
                  <button type="button" className="btn" disabled={readOnly} title={locked} onClick={addElement}>+ {t(labels[details.value.type].add)}</button>
                </div>
              )}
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
      {dialog?.kind === "leave" && (
        <Modal label={t("Discard changes")} onClose={() => setDialog(null)}>
          <h2>{t("Discard your changes?")}</h2>
          <div>{t("The value you edited has not been saved.")}</div>
          <div className="acts">
            <button className="btn" onClick={() => setDialog(null)}>{t("Keep editing")}</button>
            <button
              className="btn bad"
              onClick={() => {
                const next = dialog.key;
                setDialog(null);
                setDraft(null);
                if (next !== null) void read(next);
                else if (dialog.create) setDialog({ kind: "new" });
              }}
            >
              {t("Discard changes")}
            </button>
          </div>
        </Modal>
      )}
      {dialog?.kind === "new" && (
        <NewKeyDialog
          id={id}
          taken={keys.map((k) => k.key)}
          onCreated={(key, kind) => void created(key, kind)}
          onClose={() => setDialog(null)}
        />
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
          {ttl !== null && <button type="button" className="btn lead" onClick={() => onSave(null)}>{t("Remove expiry")}</button>}
          <button type="button" className="btn" onClick={onClose}>{t("Cancel")}</button>
          <button type="submit" className="btn pri">{t("Save changes")}</button>
        </div>
      </form>
    </Modal>
  );
}
