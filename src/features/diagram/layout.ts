/** Where the boxes and foreign key lines of a diagram go. Shared by the screen and the PNG. */
import type { DiagramRelation, DiagramTable } from "../../ipc";

export const HEADER = 32;
export const ROW = 27;
export const PADDING = 12;
/** The advance of one character of the 12.5px monospace font. */
export const CHAR = 7.6;
const MIN_WIDTH = 230;
const MAX_WIDTH = 440;
const GAP_X = 100;
const GAP_Y = 40;
const MARGIN = 40;
/** A taller column of boxes goes on in another one beside it. */
const MAX_HEIGHT = 1600;
/** How far a line leaves a box before turning, when both ends are on the same side. */
const STUB = 24;

export interface Point { x: number; y: number }
export type Positions = Record<string, Point>;
export interface Box extends Point { table: DiagramTable; width: number; height: number }

/** The mark and type written at the right of a column. */
export const detail = (column: DiagramTable["columns"][number]) =>
  [column.primary && "PK", column.foreign && "FK", column.dataType].filter(Boolean).join(" ");

export const boxWidth = (table: DiagramTable) =>
  Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, ...[
    table.name.length,
    ...table.columns.map((column) => column.name.length + detail(column).length + 3),
  ].map((length) => Math.ceil(length * CHAR) + PADDING * 2)));

export const boxHeight = (table: DiagramTable) => HEADER + table.columns.length * ROW;

/** `text` cut to what `width` pixels hold. */
export function fit(text: string, width: number) {
  const max = Math.max(1, Math.floor(width / CHAR));
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

/** Tables with no foreign key first, then each table one step past what it references. */
function ranks(tables: DiagramTable[], relations: DiagramRelation[]) {
  const targets: Record<string, string[]> = {};
  for (const r of relations) if (r.table !== r.target) (targets[r.table] ??= []).push(r.target);
  const rank = new Map<string, number>();
  const open = new Set<string>();
  const visit = (name: string): number => {
    const known = rank.get(name);
    if (known !== undefined) return known;
    // A cycle of foreign keys: ignore the key that closes it.
    if (open.has(name)) return -1;
    open.add(name);
    const value = Math.max(-1, ...(targets[name] ?? []).map(visit)) + 1;
    open.delete(name);
    rank.set(name, value);
    return value;
  };
  for (const table of tables) visit(table.name);
  return rank;
}

/** Referenced tables on the left, those that reference them to their right; unrelated ones last. */
export function arrange(tables: DiagramTable[], relations: DiagramRelation[]): Positions {
  const rank = ranks(tables, relations);
  const related = new Set(relations.flatMap((r) => [r.table, r.target]));
  const groups: DiagramTable[][] = [];
  for (const table of tables) if (related.has(table.name)) (groups[rank.get(table.name)!] ??= []).push(table);

  const positions: Positions = {};
  let x = MARGIN;
  /** Stacks boxes downwards from the current column, starting new ones when it is full. */
  const place = (group: DiagramTable[]) => {
    let y = MARGIN;
    let width = 0;
    for (const table of group) {
      if (y > MARGIN && y + boxHeight(table) > MAX_HEIGHT) {
        x += width + GAP_X;
        y = MARGIN;
        width = 0;
      }
      positions[table.name] = { x, y };
      y += boxHeight(table) + GAP_Y;
      width = Math.max(width, boxWidth(table));
    }
    if (width) x += width + GAP_X;
  };

  for (const group of groups.filter(Boolean)) {
    // Next to what it references, so fewer lines cross.
    const height = (name: string) => {
      const ys = relations.filter((r) => r.table === name && positions[r.target]).map((r) => positions[r.target].y);
      return ys.length ? ys.reduce((a, b) => a + b) / ys.length : Infinity;
    };
    const order = new Map(group.map((t) => [t.name, height(t.name)]));
    place([...group].sort((a, b) => order.get(a.name)! - order.get(b.name)! || 0));
  }

  const alone = tables.filter((t) => !related.has(t.name));
  const columns = Math.ceil(Math.sqrt(alone.length));
  for (let i = 0; i < alone.length; i += columns) place(alone.slice(i, i + columns));
  return positions;
}

export const boxes = (tables: DiagramTable[], positions: Positions): Box[] =>
  tables.map((table) => ({ table, ...positions[table.name], width: boxWidth(table), height: boxHeight(table) }));

/** The height of the line of a column, or of the header when it is not found. */
const anchor = (box: Box, column: string) => {
  const index = box.table.columns.findIndex((c) => c.name === column);
  return box.y + (index < 0 ? HEADER / 2 : HEADER + index * ROW + ROW / 2);
};

/** One line per foreign key, from its first column to the column it references. */
export function routes(all: Box[], relations: DiagramRelation[]): Point[][] {
  const byName = new Map(all.map((box) => [box.table.name, box]));
  return relations.flatMap((relation) => {
    const from = byName.get(relation.table);
    const to = byName.get(relation.target);
    if (!from || !to) return [];
    const y1 = anchor(from, relation.columns[0]);
    const y2 = anchor(to, relation.targetColumns[0]);
    let x1: number, x2: number, turn: number;
    const left = to.x + to.width < from.x;
    if (left || from.x + from.width < to.x) {
      [x1, x2] = left ? [from.x, to.x + to.width] : [from.x + from.width, to.x];
      // In the gap beside the referencing table, so a far target does not put the turn inside a box.
      turn = x1 + Math.sign(x2 - x1) * Math.min(GAP_X / 2, Math.abs(x2 - x1) / 2);
    } else {
      // One above the other, or a table referencing itself: around the right side.
      [x1, x2] = [from.x + from.width, to.x + to.width];
      turn = Math.max(x1, x2) + STUB;
    }
    return [[{ x: x1, y: y1 }, { x: turn, y: y1 }, { x: turn, y: y2 }, { x: x2, y: y2 }]];
  });
}

/** The size that holds every box and line, with a margin. */
export function extent(all: Box[], lines: Point[][]) {
  return {
    width: Math.max(0, ...all.map((b) => b.x + b.width), ...lines.flat().map((p) => p.x)) + MARGIN,
    height: Math.max(0, ...all.map((b) => b.y + b.height)) + MARGIN,
  };
}
