import { useRef, type KeyboardEvent } from "react";
import { useT } from "../../app/store";
import { JsonInput } from "../code/JsonInput";
import { usePreferences } from "../settings/preferences";
import { badNames, commands, isScore, problem, type Draft, type Editable, type Row } from "./edit";

export const labels: Record<Exclude<Editable["type"], "string">, { add: string; a: string; b?: string }> = {
  hash: { add: "Add field", a: "Field", b: "Value" },
  list: { add: "Add item", a: "Item" },
  set: { add: "Add member", a: "Member" },
  zset: { add: "Add member", a: "Member", b: "Score" },
};

interface Props {
  draft: Draft;
  onChange(draft: Draft): void;
  onSave(): void;
  onCancel(): void;
}

/** The value of a key, edited where it is shown, with the commands that saving runs. */
export function ValueEditor({ draft, onChange, onSave, onCancel }: Props) {
  const t = useT();
  const { tabWidth, indentWith } = usePreferences((s) => s.values);
  const { type } = draft.details.value;
  const label = type === "string" ? null : labels[type];
  const second = label?.b;
  const bad = badNames(draft);
  const error = problem(draft);
  const lines = commands(draft);
  const added = useRef<number | null>(null);

  let json: unknown = null;
  if (!label) {
    try {
      const parsed = JSON.parse(draft.text);
      if (parsed && typeof parsed === "object") json = parsed;
    } catch {
      // Plain text.
    }
  }

  const change = (id: number, key: "a" | "b", next: string) => onChange({ ...draft, rows: draft.rows.map((r) => (r.id === id ? { ...r, [key]: next } : r)) });
  const add = () => {
    const row: Row = { id: 1 + Math.max(-1, ...draft.rows.map((r) => r.id)), a: "", b: type === "zset" ? "0" : "" };
    added.current = row.id;
    onChange({ ...draft, rows: [...draft.rows, row] });
  };
  const keys = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onCancel();
    } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      onSave();
    }
  };

  return (
    <div className="redit" onKeyDown={keys}>
      {!label ? (
        <>
          {/^\s*[[{]/.test(draft.text) ? (
            <JsonInput className="rtext" aria-label={t("Value")} autoFocus value={draft.text} onChange={(e) => onChange({ ...draft, text: e.target.value })} />
          ) : (
            <textarea className="mono rtext" aria-label={t("Value")} spellCheck={false} autoFocus value={draft.text} onChange={(e) => onChange({ ...draft, text: e.target.value })} />
          )}
          <div className="rline">
            <span className="mu">{t(json ? "Valid JSON" : "Plain text")}</span>
            {!!json && (
              <button type="button" className="btn sp" onClick={() => onChange({ ...draft, text: JSON.stringify(json, null, indentWith === "tabs" ? "\t" : tabWidth) })}>{t("Format")}</button>
            )}
          </div>
        </>
      ) : (
        <>
          <div className="rrows">
            <div className={`rrow rhead ${second ? "two" : "one"}`}>
              <span>{t(label.a)}</span>
              {second && <span>{t(second)}</span>}
              <span />
            </div>
            {draft.rows.map((row, i) => (
              <div key={row.id} className={`rrow ${second ? "two" : "one"}`}>
                <input
                  aria-label={`${t(label.a)} ${i + 1}`}
                  className={`mono ${bad.has(row.id) ? "bad" : ""}`}
                  value={row.a}
                  spellCheck={false}
                  autoCapitalize="off"
                  autoFocus={added.current === row.id || (added.current === null && (draft.focus === undefined ? i === 0 : draft.focus === row.id))}
                  onChange={(e) => change(row.id, "a", e.target.value)}
                />
                {second && (
                  <input
                    aria-label={`${t(second)} ${i + 1}`}
                    className={`mono ${type === "zset" && !isScore(row.b) ? "bad" : ""}`}
                    value={row.b}
                    spellCheck={false}
                    autoCapitalize="off"
                    onChange={(e) => change(row.id, "b", e.target.value)}
                  />
                )}
                <button type="button" className="rdel" aria-label={t("Remove row {0}", i + 1)} title={t("Remove row {0}", i + 1)} onClick={() => onChange({ ...draft, rows: draft.rows.filter((r) => r.id !== row.id) })}>×</button>
              </div>
            ))}
          </div>
          <div className="rline">
            <button type="button" className="btn" onClick={add}>{t(label.add)}</button>
          </div>
        </>
      )}
      {error && <div className="rerr" role="alert">{t(error)}</div>}
      <div className="rcmds">
        <div className="cap">{t("Commands to run")}</div>
        {lines.length ? <pre className="mono">{lines.join("\n")}</pre> : <div className="mu">{t("No changes yet.")}</div>}
      </div>
    </div>
  );
}
