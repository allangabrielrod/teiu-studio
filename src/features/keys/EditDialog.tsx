import { useState } from "react";
import { Modal } from "../../app/Modal";
import { useT } from "../../app/store";
import type { KeyValue } from "../../ipc";

/** One element while it is edited: a list item or set member uses `a` alone. */
interface Row { id: number; a: string; b: string }

type Editable = Exclude<KeyValue, { type: "other" }>;

const labels: Record<Exclude<Editable["type"], "string">, { add: string; a: string; b?: string }> = {
  hash: { add: "Add field", a: "Field", b: "Value" },
  list: { add: "Add item", a: "Value" },
  set: { add: "Add member", a: "Member" },
  zset: { add: "Add member", a: "Member", b: "Score" },
};

function rowsOf(value: Editable): Row[] {
  const pairs: [string, string][] =
    value.type === "hash" ? value.fields
    : value.type === "zset" ? value.members
    : value.type === "list" ? value.items.map((item) => [item, ""])
    : value.type === "set" ? value.members.map((member) => [member, ""])
    : [];
  return pairs.map(([a, b], id) => ({ id, a, b }));
}

function valueOf(type: Editable["type"], text: string, rows: Row[]): Editable {
  const pairs = rows.map((r): [string, string] => [r.a, r.b]);
  switch (type) {
    case "string":
      return { type, value: text };
    case "hash":
      return { type, fields: pairs };
    case "zset":
      return { type, members: pairs.map(([member, score]) => [member, score.trim()]) };
    case "list":
      return { type, items: rows.map((r) => r.a) };
    case "set":
      return { type, members: rows.map((r) => r.a) };
  }
}

interface Props {
  name: string;
  value: Editable;
  onSave(value: KeyValue): void;
  onClose(): void;
}

export function EditDialog({ name, value, onSave, onClose }: Props) {
  const t = useT();
  const [text, setText] = useState(value.type === "string" ? value.value : "");
  const [rows, setRows] = useState(() => rowsOf(value));
  const change = (id: number, key: "a" | "b", next: string) => setRows(rows.map((r) => (r.id === id ? { ...r, [key]: next } : r)));
  const label = value.type === "string" ? null : labels[value.type];
  const second = label?.b;
  return (
    <Modal label={t("Edit value")} onClose={onClose} width={600}>
      <h2 className="mono">{name}</h2>
      <form className="key-edit" onSubmit={(e) => { e.preventDefault(); onSave(valueOf(value.type, text, rows)); }}>
        {!label ? (
          <textarea aria-label={t("Value")} className="mono" rows={12} value={text} onChange={(e) => setText(e.target.value)} autoFocus spellCheck={false} />
        ) : (
          <>
            <div className="key-rows">
              {rows.map((row, i) => (
                <div key={row.id} className="key-row">
                  <input aria-label={`${t(label.a)} ${i + 1}`} className="mono" value={row.a} onChange={(e) => change(row.id, "a", e.target.value)} spellCheck={false} />
                  {second && <input aria-label={`${t(second)} ${i + 1}`} className="mono" value={row.b} onChange={(e) => change(row.id, "b", e.target.value)} spellCheck={false} required={value.type === "zset"} />}
                  <button type="button" className="btn" aria-label={`${t("Remove")} ${i + 1}`} onClick={() => setRows(rows.filter((r) => r.id !== row.id))}>×</button>
                </div>
              ))}
            </div>
            <button type="button" className="btn" style={{ alignSelf: "flex-start" }} onClick={() => setRows([...rows, { id: 1 + Math.max(-1, ...rows.map((r) => r.id)), a: "", b: "" }])}>
              {t(label.add)}
            </button>
          </>
        )}
        <div className="acts">
          <button type="button" className="btn" onClick={onClose}>{t("Cancel")}</button>
          <button type="submit" className="btn pri">{t("Save changes")}</button>
        </div>
      </form>
    </Modal>
  );
}
