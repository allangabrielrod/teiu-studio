import { useUnsaved } from "../update/unsaved";
import { useRef, type KeyboardEvent, type ReactNode } from "react";
import { useT } from "../../app/store";
import { Code } from "../code/Code";
import { JsonInput } from "../code/JsonInput";
import { usePreferences } from "../settings/preferences";
import { TYPES, badNames, command, field, invalid, isBranch, problem, toText, typed, type Draft, type Field, type Type } from "./edit";

interface Props {
  draft: Draft;
  collection: string;
  /** The server is being written to, or writing is not allowed. */
  locked: boolean;
  /** The server's answer to the last save. */
  failure: ReactNode;
  onChange(draft: Draft): void;
  onSave(): void;
  onCancel(): void;
}

/** A document's card while it is edited. */
export function DocumentEditor({ draft, collection, locked, failure, onChange, onSave, onCancel }: Props) {
  const t = useT();
  const { tabWidth, indentWith } = usePreferences((s) => s.values);
  const indent = indentWith === "tabs" ? "\t" : " ".repeat(tabWidth);
  const added = useRef<number | null>(null);
  const opened = useRef(JSON.stringify(draft.fields));
  useUnsaved(JSON.stringify(draft.fields) !== opened.current);
  const error = problem(draft);
  const lines = command(draft, collection);
  const unsaveable = locked || !!error || !lines;
  const isNew = draft.original === undefined;
  const id = draft.fields.find((f) => f.name === "_id");

  /** The fields with one of them, at any depth, replaced or removed. */
  const changed = (fields: Field[], target: number, to: (f: Field) => Field | null): Field[] =>
    fields.flatMap((f) => {
      if (f.id !== target) return [{ ...f, children: changed(f.children, target, to) }];
      const next = to(f);
      return next ? [next] : [];
    });
  const update = (target: number, to: (f: Field) => Field | null) => onChange({ ...draft, fields: changed(draft.fields, target, to) });
  const fresh = () => {
    const made = field("", "string");
    added.current = made.id;
    return made;
  };
  const retype = (f: Field, type: Type): Field => {
    const value = type === "bool" ? (f.value === "false" ? "false" : "true") : isBranch(type) || type === "null" || isBranch(f.type) ? "" : f.value;
    return { ...f, type, value, children: isBranch(type) ? f.children : [] };
  };

  const keys = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onCancel();
    } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      if (!unsaveable) onSave();
    }
  };

  const rows = (fields: Field[], depth: number, inArray: boolean): ReactNode => {
    const bad = inArray ? new Set<number>() : badNames(fields);
    return fields.map((f, i) => {
      const fixed = depth === 0 && !isNew && f.name === "_id" && f.from === "_id";
      return (
        <div key={f.id} style={{ display: "contents" }}>
          <div className="mrow">
            <div className="mkey" style={{ paddingLeft: depth * 18 }}>
              {inArray ? (
                <span className="mono mu">{i}</span>
              ) : (
                <input className={`mono ${bad.has(f.id) ? "bad" : ""}`} aria-label={t("Field name")} value={f.name} disabled={fixed} autoFocus={added.current === f.id} spellCheck={false} autoCapitalize="off" onChange={(e) => update(f.id, (x) => ({ ...x, name: e.target.value }))} />
              )}
            </div>
            <select aria-label={t("Type")} value={f.type} disabled={fixed || f.type === "other"} onChange={(e) => update(f.id, (x) => retype(x, e.target.value as Type))}>
              {Object.entries(TYPES).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
              {f.type === "other" && <option value="other">{t("Other")}</option>}
            </select>
            <div className="mval">
              {f.type === "bool" ? (
                <select aria-label={t("Value")} value={f.value} onChange={(e) => update(f.id, (x) => ({ ...x, value: e.target.value }))}>
                  <option value="true">{String(true)}</option>
                  <option value="false">{String(false)}</option>
                </select>
              ) : f.type === "null" ? (
                <span className="mono mu">{String(null)}</span>
              ) : isBranch(f.type) ? (
                <button type="button" className="btn" onClick={() => update(f.id, (x) => ({ ...x, children: [...x.children, fresh()] }))}>{t(f.type === "array" ? "Add item" : "Add field")}</button>
              ) : (
                <input className={`mono ${invalid(f) ? "bad" : ""}`} aria-label={t("Value")} value={f.value} disabled={fixed || f.type === "other"} spellCheck={false} autoCapitalize="off" onChange={(e) => update(f.id, (x) => ({ ...x, value: e.target.value }))} />
              )}
            </div>
            <div>
              {!fixed && (
                <button type="button" className="rdel" aria-label={t("Remove {0}", inArray ? String(i) : f.name)} title={t("Remove {0}", inArray ? String(i) : f.name)} onClick={() => update(f.id, () => null)}>×</button>
              )}
            </div>
          </div>
          {isBranch(f.type) && rows(f.children, depth + 1, f.type === "array")}
        </div>
      );
    });
  };

  return (
    <article className="doc medit" aria-label={t(isNew ? "New document" : "Edit document")} onKeyDown={keys}>
      <div className="mhead">
        <button type="button" className={`tab ${draft.tab === "fields" ? "on" : ""}`} aria-pressed={draft.tab === "fields"} disabled={!!draft.bad} onClick={() => onChange({ ...draft, tab: "fields" })}>{t("Fields")}</button>
        <button type="button" className={`tab ${draft.tab === "json" ? "on" : ""}`} aria-pressed={draft.tab === "json"} onClick={() => draft.tab === "json" || onChange({ ...draft, tab: "json", text: toText(draft.fields, indent) })}>JSON</button>
        <span className="sp mu mono">{id?.type === "oid" ? `ObjectId("${id.value}")` : ""}</span>
        <button type="button" className="btn" onClick={onCancel}>{t("Cancel")}</button>
        <button type="button" className="btn pri" disabled={unsaveable} onClick={onSave}>{t(isNew ? "Insert document" : "Save changes")}</button>
      </div>
      {draft.tab === "fields" ? (
        <div className="mrows">
          {rows(draft.fields, 0, false)}
          <div>
            <button type="button" className="btn" onClick={() => onChange({ ...draft, fields: [...draft.fields, fresh()] })}>{t("Add field")}</button>
          </div>
        </div>
      ) : (
        <JsonInput className="mjson" aria-label={t("Document as JSON")} autoFocus value={draft.text} onChange={(e) => onChange(typed(draft, e.target.value))} />
      )}
      {error && <div className="rerr" role="alert">{t(error)}</div>}
      {failure}
      <div className="rcmds">
        <div className="cap">{t("Command to run")}</div>
        {lines ? <pre className="mono"><Code code={lines} engine="mongodb" /></pre> : <div className="mu">{t("No changes yet.")}</div>}
      </div>
    </article>
  );
}
