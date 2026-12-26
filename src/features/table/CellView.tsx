import { useRef, useState, type TdHTMLAttributes } from "react";
import { useT } from "../../app/store";
import type { Cell } from "../../ipc";

interface Props {
  label: string;
  /** `undefined` is a column of a new row left to the server's default. */
  value: Cell | undefined;
  /** The value before the edit, when edited. */
  old?: Cell;
  deleted?: boolean;
  /** Missing when the cell cannot be edited. */
  onChange?(value: Cell): void;
  /** What selecting the cell needs on it. */
  select?: TdHTMLAttributes<HTMLTableCellElement>;
  /** A JSON value opens in the side panel instead of being edited in place. */
  json?: { label: string; open(): void };
}

const Value = ({ value }: { value: Cell | undefined }) =>
  value === undefined ? <span className="mu">—</span> : value === null ? <span className="mu">NULL</span> : <>{value}</>;

export function CellView({ label, value, old, deleted, onChange, select, json }: Props) {
  const t = useT();
  const [draft, setDraft] = useState<string | null>(null);
  // Leaving without typing must not turn NULL into an empty text.
  const typed = useRef(false);

  const start = () => {
    if (!onChange) return;
    typed.current = false;
    setDraft(value ?? "");
  };
  const finish = (result?: Cell) => {
    if (draft === null) return;
    setDraft(null);
    if (result !== undefined) onChange?.(result);
  };

  if (draft !== null) {
    return (
      <td {...select}>
        <input
          className="cell-input mono"
          aria-label={label}
          autoFocus
          value={draft}
          onChange={(e) => {
            typed.current = true;
            setDraft(e.target.value);
          }}
          onBlur={() => finish(typed.current ? draft : undefined)}
          onKeyDown={(e) => {
            if (e.key === "Enter") finish(typed.current ? draft : undefined);
            if (e.key === "Escape") {
              // A blur on the way out must not commit either.
              typed.current = false;
              finish();
            }
          }}
        />
        {/* Keeps the focus, so the input does not commit first. */}
        <button className="row-act" title={t("Set to NULL")} onMouseDown={(e) => e.preventDefault()} onClick={() => finish(null)}>NULL</button>
      </td>
    );
  }

  if (json) {
    const preview = <button className="jcell mono" aria-label={json.label} title={value ?? undefined} onClick={(e) => {
      // With a modifier the click selects the cell.
      if (!e.shiftKey && !e.metaKey && !e.ctrlKey) json.open();
    }}><Value value={value} /></button>;
    return (
      <td
        {...select}
        tabIndex={0}
        onDoubleClick={json.open}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            json.open();
          }
        }}
      >
        {deleted ? <s>{preview}</s> : preview}
        {old !== undefined && <> <span className="chip on">{t("edited")}</span></>}
      </td>
    );
  }

  const shown = <Value value={value} />;
  return (
    <td
      {...select}
      title={value ?? undefined}
      tabIndex={onChange ? 0 : undefined}
      onDoubleClick={start}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          start();
        }
      }}
    >
      {deleted ? <s>{shown}</s> : old !== undefined ? <><b>{shown}</b> <span className="mu">← <Value value={old} /></span></> : shown}
    </td>
  );
}
