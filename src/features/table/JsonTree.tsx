/** The tree view of a JSON document: expand, edit values and keys, add and remove. */
import { useRef, useState } from "react";
import { useT } from "../../app/store";
import * as doc from "./jsonDoc";

interface Props {
  root: doc.JsonNode;
  editable: boolean;
  onChange(root: doc.JsonNode): void;
  selected: doc.JsonPath | null;
  onSelect(path: doc.JsonPath | null): void;
}

/** A field in a row of the tree: Enter or leaving it keeps what was typed, Esc undoes it. */
function InlineInput({ label, initial, className, onKeep, onUndo }: {
  label: string;
  initial: string;
  className?: string;
  /** `leaving` when the field lost the focus. */
  onKeep(text: string, leaving: boolean): void;
  onUndo(): void;
}) {
  const [text, setText] = useState(initial);
  const undone = useRef(false);
  return (
    <input
      className={`jin mono ${className ?? ""}`}
      aria-label={label}
      autoFocus
      spellCheck={false}
      autoCapitalize="off"
      autoCorrect="off"
      value={text}
      onFocus={(e) => e.target.select()}
      onChange={(e) => setText(e.target.value)}
      onBlur={() => {
        if (!undone.current) onKeep(text, true);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          onKeep(text, false);
        }
        if (e.key === "Escape") {
          e.stopPropagation();
          undone.current = true;
          onUndo();
        }
      }}
    />
  );
}

export function JsonTree({ root, editable, onChange, selected, onSelect }: Props) {
  const t = useT();
  const [shut, setShut] = useState<Record<string, boolean>>({});
  const [editing, setEditing] = useState<{ id: string; what: "key" | "value" } | null>(null);
  const [keyError, setKeyError] = useState("");
  const selectedId = selected && JSON.stringify(selected);

  const stop = () => {
    setEditing(null);
    setKeyError("");
  };
  const start = (path: doc.JsonPath, what: "key" | "value") => {
    onSelect(path);
    if (!editable) return;
    setKeyError("");
    setEditing({ id: JSON.stringify(path), what });
  };
  const keepValue = (path: doc.JsonPath, initial: string, text: string) => {
    stop();
    if (text !== initial) onChange(doc.setNode(root, path, doc.typedValue(text)));
  };
  const keepKey = (path: doc.JsonPath, name: string, leaving: boolean) => {
    const renamed = doc.renameKey(root, path, name.trim());
    if (typeof renamed === "string") {
      // Leaving drops a name that cannot be used.
      if (leaving) stop();
      else setKeyError(renamed === "empty" ? t("The key name cannot be empty.") : t("A key with this name already exists here."));
      return;
    }
    stop();
    if (renamed !== root) onChange(renamed);
  };
  const add = (path: doc.JsonPath) => {
    const added = doc.addChild(root, path);
    setShut((s) => ({ ...s, [JSON.stringify(path)]: false }));
    onChange(added.root);
    onSelect(added.path);
    const inObject = doc.nodeAt(root, path).type === "object";
    setEditing({ id: JSON.stringify(added.path), what: inObject ? "key" : "value" });
  };
  const remove = (path: doc.JsonPath) => {
    stop();
    onSelect(null);
    onChange(doc.removeNode(root, path));
  };

  /** `key` is the name in an object, or the position in an array; the root value alone has none. */
  const row = (node: doc.JsonNode, path: doc.JsonPath, key: string | null, named: boolean): React.ReactNode => {
    const id = JSON.stringify(path);
    const branch = node.type !== "scalar";
    const closed = !!shut[id];
    const name = key ?? "";
    const renaming = editing?.id === id && editing.what === "key";
    const typing = editing?.id === id && editing.what === "value" && !branch;
    const kind = node.type !== "scalar" ? "" : node.raw.startsWith('"') ? "str" : /^[-\d]/.test(node.raw) ? "num" : "lit";
    return (
      <div key={id}>
        <div
          role="treeitem"
          aria-expanded={branch ? !closed : undefined}
          aria-selected={selectedId === id}
          className={`jrow ${selectedId === id ? "on" : ""}`}
          style={{ paddingLeft: 8 + Math.max(0, path.length - 1) * 18 }}
        >
          {branch ? (
            <button className="jtw" aria-label={t("Expand or collapse {0}", name)} onClick={() => setShut((s) => ({ ...s, [id]: !closed }))}>{closed ? "▸" : "▾"}</button>
          ) : (
            <span className="jtw" />
          )}
          {key !== null && (
            <>
              {renaming ? (
                <InlineInput label={t("Name of key {0}", name)} initial={name} className="jkin" onKeep={(text, leaving) => keepKey(path, text, leaving)} onUndo={stop} />
              ) : (
                <button className={`jkey ${named && editable ? "can" : ""}`} title={named && editable ? t("Rename key") : undefined} onClick={() => (named ? start(path, "key") : onSelect(path))}>{key}</button>
              )}
              <span className="mu">:</span>
            </>
          )}
          {node.type === "scalar" ? (
            typing ? (
              <InlineInput label={t("Value of {0}", name)} initial={node.raw} onKeep={(text) => keepValue(path, node.raw, text)} onUndo={stop} />
            ) : (
              <button className={`jval ${kind}`} title={node.raw} onClick={() => start(path, "value")}>{node.raw}</button>
            )
          ) : (
            <>
              <span className="mu">{node.type === "array" ? `[ ${node.items.length} ]` : `{ ${node.entries.length} }`}</span>
              {editable && <button className="jact" aria-label={t("Add key to {0}", name)} title={t("Add key")} onClick={() => add(path)}>+</button>}
            </>
          )}
          {editable && path.length > 0 && <button className="jact" aria-label={t("Remove {0}", name)} title={t("Remove")} onClick={() => remove(path)}>×</button>}
        </div>
        {branch && !closed && children(node, path)}
      </div>
    );
  };
  const children = (node: doc.JsonNode, path: doc.JsonPath) =>
    node.type === "object"
      ? node.entries.map((e, i) => row(e.value, [...path, i], doc.keyName(e), true))
      : doc.childrenOf(node).map((item, i) => row(item, [...path, i], String(i), false));

  return (
    <>
      <div className="jtree code" role="tree">
        {root.type === "scalar" ? row(root, [], null, false) : children(root, [])}
      </div>
      {keyError && <div className="jerr" role="alert">{keyError}</div>}
      {editable && (
        <div className="bar">
          {root.type !== "scalar" && <button className="btn" onClick={() => add([])}>{t("Add key")}</button>}
          <span className="mu jhint">{t("Click a key or a value to edit. Enter keeps, Esc undoes.")}</span>
        </div>
      )}
    </>
  );
}
