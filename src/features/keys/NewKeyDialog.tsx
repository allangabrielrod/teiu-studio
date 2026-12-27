import { useState, type KeyboardEvent } from "react";
import { errorMessage } from "../../app/errors";
import { Modal } from "../../app/Modal";
import { useT } from "../../app/store";
import { api, toDbError, type DbError } from "../../ipc";
import { Code } from "../code/Code";
import { isReady, newCommands, newProblem, newValue, type NewKey, type NewType, type Row } from "./edit";
import { labels } from "./ValueEditor";
import { useUnsaved } from "../update/unsaved";

const TYPES: NewType[] = ["string", "hash", "list", "set", "zset"];
const blankRow = (id: number): Row => ({ id, a: "", b: "" });

interface Props {
  id: string;
  /** The names listed; the server refuses any other that exists. */
  taken: string[];
  onCreated(key: string, kind: NewType): void;
  onClose(): void;
}

export function NewKeyDialog({ id, taken, onCreated, onClose }: Props) {
  const t = useT();
  const [form, setForm] = useState<NewKey>({ name: "", type: "string", ttl: "", text: "", rows: [blankRow(0)] });
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<DbError | null>(null);
  useUnsaved(!!form.name || !!form.text || form.rows.some((r) => !!r.a || !!r.b));
  const set = (next: Partial<NewKey>) => {
    setFailure(null);
    setForm({ ...form, ...next });
  };
  const label = form.type === "string" ? null : labels[form.type];
  const second = label?.b;
  const columns = `rrow ${second ? "two" : "one"} ${form.type === "zset" ? "zs" : ""}`;
  const problem = newProblem(form, taken);
  const ready = isReady(form, taken);
  const rowProps = (row: Row, key: "a" | "b") => ({
    value: row[key],
    spellCheck: false,
    autoCapitalize: "off",
    onChange: (e: { target: { value: string } }) => set({ rows: form.rows.map((r) => (r.id === row.id ? { ...r, [key]: e.target.value } : r)) }),
  });

  const create = async () => {
    if (!ready || busy) return;
    setBusy(true);
    try {
      await api.createKey(id, form.name, newValue(form), form.ttl.trim() ? Number(form.ttl) : null);
      onCreated(form.name, form.type);
    } catch (error) {
      // What was typed stays.
      setFailure(toDbError(error));
      setBusy(false);
    }
  };
  const keys = (e: KeyboardEvent) => {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      void create();
    }
  };

  return (
    <Modal label={t("New key")} onClose={onClose}>
      <div className="knew" onKeyDown={keys}>
        <h2>{t("New key")}</h2>
        <label className="kf">
          <span>{t("Name")}</span>
          <input className={`mono ${taken.includes(form.name) ? "bad" : ""}`} value={form.name} onChange={(e) => set({ name: e.target.value })} placeholder="user:1002" spellCheck={false} autoCapitalize="off" autoComplete="off" autoFocus />
        </label>
        <div className="kpair">
          <label className="kf">
            <span>{t("Type")}</span>
            <select value={form.type} onChange={(e) => set({ type: e.target.value as NewType, rows: [blankRow(0)] })}>
              {TYPES.map((type) => <option key={type} value={type}>{type}</option>)}
            </select>
          </label>
          <label className="kf">
            <span>{t("Expires in (seconds)")}</span>
            <input className={`mono ${problem === "Expiry must be a whole number of seconds." ? "bad" : ""}`} value={form.ttl} onChange={(e) => set({ ttl: e.target.value })} placeholder={t("never")} inputMode="numeric" />
          </label>
        </div>
        {!label ? (
          <label className="kf">
            <span>{t("Value")}</span>
            <textarea className="mono" value={form.text} onChange={(e) => set({ text: e.target.value })} spellCheck={false} />
          </label>
        ) : (
          <>
            <div className="rrows">
              <div className={`${columns} rhead`}>
                <span>{t(label.a)}</span>
                {second && <span>{t(second)}</span>}
                <span />
              </div>
              {form.rows.map((row, i) => (
                <div key={row.id} className={columns}>
                  <input className="mono" aria-label={`${t(label.a)} ${i + 1}`} {...rowProps(row, "a")} />
                  {second && <input className="mono" aria-label={`${t(second)} ${i + 1}`} {...rowProps(row, "b")} />}
                  <button type="button" className="rdel" aria-label={t("Remove row {0}", i + 1)} title={t("Remove row {0}", i + 1)} onClick={() => set({ rows: form.rows.length > 1 ? form.rows.filter((r) => r.id !== row.id) : [blankRow(row.id + 1)] })}>×</button>
                </div>
              ))}
            </div>
            <div className="rline">
              <button type="button" className="btn" onClick={() => set({ rows: [...form.rows, blankRow(1 + Math.max(...form.rows.map((r) => r.id)))] })}>{t(label.add)}</button>
            </div>
          </>
        )}
        {(problem || failure) && <div className="rerr" role="alert">{problem ? t(problem) : errorMessage(t, failure!)}</div>}
        {ready && (
          <div className="kcmd">
            <div className="cap">{t("Commands to run")}</div>
            <pre className="mono"><Code code={newCommands(form).join("\n")} engine="redis" /></pre>
          </div>
        )}
        <div className="acts">
          <button type="button" className="btn" onClick={onClose}>{t("Cancel")}</button>
          <button type="button" className="btn pri" disabled={!ready || busy} onClick={() => void create()}>{t("Create key")}</button>
        </div>
      </div>
    </Modal>
  );
}
