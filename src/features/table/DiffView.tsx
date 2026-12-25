import { Fragment, useState } from "react";
import { useT } from "../../app/store";
import type { FileDiff, Pair, Side } from "./diff";

export type DiffLayout = "unified" | "split";

/** Unchanged lines shown around a change. */
const CONTEXT = 3;

const badges = { added: "A", modified: "M", deleted: "D" };
const classes = { added: "add", modified: "", deleted: "del" };
const kinds = { added: "New row", modified: "Modified row", deleted: "Deleted row" };

/** A line of the screen: in `unified` it holds one side, or both when unchanged. */
type Line = Pair;

/** Removed lines of a run of changes, then the added ones, as git does. */
function unified(pairs: Pair[]): Line[] {
  const lines: Line[] = [];
  let added: Line[] = [];
  for (const pair of pairs) {
    if (!pair.changed) {
      lines.push(...added, pair);
      added = [];
    } else {
      if (pair.old) lines.push({ old: pair.old, changed: true });
      if (pair.new) added.push({ new: pair.new, changed: true });
    }
  }
  return [...lines, ...added];
}

/** The lines near a change, and how many are left out before each of them. */
function hunks(lines: Line[]) {
  const shown: { line: Line; index: number; hidden: number }[] = [];
  let hidden = 0;
  // The distance to the closest change, from either side.
  const near = new Array<boolean>(lines.length).fill(false);
  lines.forEach((line, i) => {
    if (line.changed) near.fill(true, Math.max(0, i - CONTEXT), i + CONTEXT + 1);
  });
  lines.forEach((line, index) => {
    if (!near[index]) hidden++;
    else {
      shown.push({ line, index, hidden });
      hidden = 0;
    }
  });
  return { shown, rest: hidden };
}

function Code({ side }: { side?: Side }) {
  const t = useT();
  if (!side) return <span className="gtx" />;
  const [head, differs, tail] = side.parts;
  return (
    <span className="gtx">
      {head}
      {differs && <em>{differs}</em>}
      {tail}
      {side.cut && <span className="chip">{t("value cut")}</span>}
    </span>
  );
}

function Unified({ line }: { line: Line }) {
  const cls = !line.changed ? "ctx" : line.new ? "add" : "del";
  return (
    <div className={`gl ${cls}`}>
      <span className="gno">{line.old?.no}</span>
      <span className="gno">{line.new?.no}</span>
      <span className="gsg">{line.changed && (line.new ? "+" : "−")}</span>
      <Code side={line.new ?? line.old} />
    </div>
  );
}

function Half({ side, changed, sign }: { side?: Side; changed: boolean; sign: "+" | "−" }) {
  return (
    <div className={`gl ${!side ? "none" : !changed ? "ctx" : sign === "+" ? "add" : "del"}`}>
      <span className="gno">{side?.no}</span>
      <span className="gsg">{side && changed && sign}</span>
      <Code side={side} />
    </div>
  );
}

function File({ table, file, layout }: { table: string; file: FileDiff; layout: DiffLayout }) {
  const t = useT();
  const [open, setOpen] = useState(true);
  const { shown, rest } = hunks(layout === "split" ? file.pairs : unified(file.pairs));
  const gap = (count: number) => (
    <div className="ggap">{count === 1 ? t("⋯ 1 unchanged line") : t("⋯ {0} unchanged lines", count)}</div>
  );

  return (
    <div className="gfile">
      <button className="ghead" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="mu" aria-hidden="true">{open ? "▾" : "▸"}</span>
        <span className={`gbadge ${classes[file.kind]}`} aria-hidden="true">{badges[file.kind]}</span>
        <span className="mono">{table} · {file.key || t("new row")}</span>
        <span className="mu">{t(kinds[file.kind])}</span>
        <span className="gplus mono sp">+{file.plus}</span>
        <span className="gminus mono">−{file.minus}</span>
      </button>
      {open && (
        <div className="glines mono">
          {file.pairs.length === 0 && <div className="ggap">{t("All columns take their defaults.")}</div>}
          {shown.map(({ line, index, hidden }) => (
            <Fragment key={index}>
              {hidden > 0 && gap(hidden)}
              {layout === "split" ? (
                <div className="gpair">
                  <Half side={line.old} changed={line.changed} sign="−" />
                  <Half side={line.new} changed={line.changed} sign="+" />
                </div>
              ) : (
                <Unified line={line} />
              )}
            </Fragment>
          ))}
          {rest > 0 && gap(rest)}
        </div>
      )}
    </div>
  );
}

export function DiffView({ table, files, layout }: { table: string; files: FileDiff[]; layout: DiffLayout }) {
  return (
    <div className="gbody">
      {files.map((file) => <File key={file.id} table={table} file={file} layout={layout} />)}
    </div>
  );
}
