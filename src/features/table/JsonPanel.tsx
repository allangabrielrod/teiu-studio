/** The side panel that views and edits one JSON value, as a tree or as text (`JsonTree`, `JsonText`). */
import { useEffect, useRef, useState } from "react";
import { keyLabel } from "../../app/shortcuts";
import { useT } from "../../app/store";
import type { Cell, Column } from "../../ipc";
import * as doc from "./jsonDoc";
import { JsonTree } from "./JsonTree";

interface Props {
  column: Column;
  /** The table and the row the value is in. */
  where: string;
  engine: string;
  /** `undefined` is a column of a new row left to the server's default. */
  value: Cell | undefined;
  /** The loaded value, when the row was loaded. */
  original?: Cell;
  /** The value arrived cut: it is not all there, so it cannot be edited. */
  clipped?: boolean;
  /** Missing when the value can only be read. */
  onSave?(value: Cell): void;
  onClose(): void;
}

/** Highlights the text behind the text box. */
function Highlight({ text }: { text: string }) {
  const parts = text.split(/("(?:\\.|[^"\\\n])*"?(?:(?=\s*:))?|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null|[{}[\],:])/);
  return (
    <pre className="jhl" aria-hidden="true">
      {parts.map((part, i) => {
        if (!(i % 2)) return part;
        const kind = part.startsWith('"') ? (/^\s*:/.test(parts[i + 1]) ? "tk" : "ts") : /^[{}[\],:]$/.test(part) ? "tp" : "tn";
        return <span key={i} className={kind}>{part}</span>;
      })}
      {"\n"}
    </pre>
  );
}

const initialDraft = (value: Cell | undefined) =>
  typeof value === "string" && doc.jsonError(value) === null ? doc.writeJson(doc.parseJson(value), true) : value;

export function JsonPanel({ column, where, engine, value, original, clipped, onSave, onClose }: Props) {
  const t = useT();
  const panel = useRef<HTMLElement>(null);
  // `null` is SQL NULL, which is not the JSON document `null`.
  const [draft, setDraft] = useState(() => initialDraft(value));
  const error = typeof draft === "string" ? doc.jsonError(draft) : null;
  const root = typeof draft === "string" && error === null ? doc.parseJson(draft) : null;
  const [mode, setMode] = useState<"tree" | "text">(() => (root && root.type !== "scalar" ? "tree" : "text"));
  const [selected, setSelected] = useState<doc.JsonPath | null>(null);
  const [note, setNote] = useState("");
  const tree = mode === "tree" && !!root;
  const editable = !!onSave && !clipped;

  const next = (): Cell | undefined => (typeof draft === "string" ? doc.savedJson(draft, original, value) : draft);

  useEffect(() => {
    panel.current?.focus();
  }, []);

  const change = (root: doc.JsonNode) => {
    setNote("");
    setDraft(doc.writeJson(root, true));
  };
  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setNote(t("Copied to the clipboard."));
    } catch {
      setNote(t("Couldn't copy. Press {0}.", keyLabel("C")));
    }
  };
  const save = () => {
    const result = next();
    if (result === undefined) return;
    onSave!(result);
    onClose();
  };

  const path = root && selected && tree ? doc.sqlPath(engine, column.name, root, selected) : null;

  return (
    <aside
      className="jdrawer"
      aria-label={t("JSON editor")}
      ref={panel}
      tabIndex={-1}
      onKeyDown={(e) => {
        // Closing must not throw away what was typed.
        if (e.key === "Escape" && (!editable || draft === initialDraft(value))) onClose();
      }}
    >
      <div className="bar">
        <b>{column.name}</b>
        <span className="chip">{column.dataType}</span>
        <span className="mu mono jwhere" title={where}>{where}</span>
        <button className="btn sp jx" aria-label={t("Close")} title={t("Close")} onClick={onClose}>×</button>
      </div>
      <div className="bar tabbar">
        <button className={`tab ${tree ? "on" : ""}`} aria-pressed={tree} disabled={!root} onClick={() => setMode("tree")}>{t("Tree")}</button>
        <button className={`tab ${tree ? "" : "on"}`} aria-pressed={!tree} onClick={() => setMode("text")}>{t("Text")}</button>
        <button className="btn sp" disabled={!root} onClick={() => change(root!)}>{t("Format")}</button>
        <button className="btn" disabled={typeof draft !== "string"} onClick={() => void copy(draft as string)}>{t("Copy value")}</button>
      </div>
      {clipped && <div className="note-line mu">{t("This value was cut at 10,000 characters, so it cannot be edited.")}</div>}
      {draft === null && <div className="note-line mu">{editable ? t("This value is SQL NULL. Type JSON to replace it.") : t("This value is SQL NULL.")}</div>}
      {draft === undefined && <div className="note-line mu">{t("The column takes its default. Type JSON to set it.")}</div>}
      {tree ? (
        <JsonTree root={root} editable={editable} onChange={change} selected={selected} onSelect={setSelected} />
      ) : (
        <div className="jed">
          <div className="jstack">
            <Highlight text={draft ?? ""} />
            <textarea
              className="jta"
              aria-label={t("JSON text")}
              spellCheck={false}
              autoCapitalize="off"
              autoCorrect="off"
              readOnly={!editable}
              value={draft ?? ""}
              onChange={(e) => {
                setNote("");
                setMode("text");
                setDraft(e.target.value);
              }}
            />
          </div>
        </div>
      )}
      {error !== null && !clipped && (
        <div className="jerr" role="alert">
          <b>{t("Invalid JSON")}</b> <span className="mono">{error}</span>
        </div>
      )}
      {path && (
        <div className="bar jpath">
          <span className="mono" title={path}>{path}</span>
          <button className="btn" onClick={() => void copy(path)}>{t("Copy path")}</button>
        </div>
      )}
      {note && <div className="note-line mu" role="status">{note}</div>}
      {editable && (
        <>
          <div className="bar under">
            {column.nullable && <button className="btn" onClick={() => { setDraft(null); setMode("text"); }}>{t("Set to NULL")}</button>}
            <button className="btn sp" onClick={onClose}>{t("Cancel")}</button>
            <button className="btn pri" disabled={draft === undefined || error !== null} onClick={save}>{t("Save change")}</button>
          </div>
          <div className="mu jfoot">{t("Saved changes are only sent to the database after you review and apply them.")}</div>
        </>
      )}
    </aside>
  );
}
