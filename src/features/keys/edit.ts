/** A key's value while it is edited in place: its rows, what is wrong and what saving runs. */
import { create } from "zustand";
import type { KeyDetails, KeyValue } from "../../ipc";

export type Editable = Exclude<KeyValue, { type: "other" }>;

/** One element: a list item or set member uses `a` alone. */
export interface Row { id: number; a: string; b: string }

export interface Draft {
  /** The connection and database it belongs to. */
  owner: string;
  /** The key as it was read: saving is refused if it changed since. */
  details: KeyDetails & { value: Editable };
  text: string;
  rows: Row[];
}

/** Kept outside the screen, so that leaving it does not lose what was typed. */
export const useKeyDraft = create<{ draft: Draft | null }>(() => ({ draft: null }));

export function rowsOf(value: Editable): Row[] {
  const pairs: [string, string][] =
    value.type === "hash" ? value.fields
    : value.type === "zset" ? value.members
    : value.type === "list" ? value.items.map((item) => [item, ""])
    : value.type === "set" ? value.members.map((member) => [member, ""])
    : [];
  return pairs.map(([a, b], id) => ({ id, a, b }));
}

export function valueOf({ details, text, rows }: Draft): Editable {
  const { type } = details.value;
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

/** What the server reads as a score, infinities included. */
export const isScore = (text: string) => /^[+-]?((\d+(\.\d*)?|\.\d+)(e[+-]?\d+)?|inf(inity)?)$/i.test(text.trim());

/** The rows whose name cannot be saved: written twice, or left empty when added or renamed. */
export function badNames({ details, rows }: Draft): Set<number> {
  if (details.value.type === "string" || details.value.type === "list") return new Set();
  const names = rows.map((r) => r.a);
  const before = new Map(rowsOf(details.value).map((r) => [r.id, r.a]));
  return new Set(rows.filter((r) => (r.a === "" && before.get(r.id) !== "") || names.indexOf(r.a) !== names.lastIndexOf(r.a)).map((r) => r.id));
}

/** Why the draft cannot be saved, or `null`. */
export function problem(draft: Draft): string | null {
  const { type } = draft.details.value;
  if (type === "string") return null;
  if (!draft.rows.length) return "A key cannot be empty. Use Delete instead.";
  if (type === "list") return null;
  const bad = badNames(draft);
  if (bad.size) {
    if (draft.rows.some((r) => bad.has(r.id) && r.a === "")) return type === "hash" ? "Field names cannot be empty." : "Members cannot be empty.";
    return type === "hash" ? "Field names must be unique." : "Members must be unique.";
  }
  if (type === "zset" && draft.rows.some((r) => !isScore(r.b))) return "Scores must be numbers.";
  return null;
}

/** A word as `redis-cli` reads it. Keys and values arrive already escaped with backslashes. */
const word = (text: string) => (/^[^\s"'\\]+$/.test(text) ? text : `"${text.replace(/"/g, '\\"').replace(/\n/g, "\\n").replace(/\r/g, "\\r").replace(/\t/g, "\\t")}"`);

/** The commands saving runs, in the order the app sends them (see `redis_store.rs`). */
export function commands(draft: Draft): string[] {
  const { key, ttl, value: old } = draft.details;
  const next = valueOf(draft);
  const k = word(key);
  const line = (name: string, words: string[]) => (words.length ? [`${name} ${k} ${words.map(word).join(" ")}`] : []);

  if (old.type === "string" && next.type === "string") return old.value === next.value ? [] : [`SET ${k} ${word(next.value)} KEEPTTL`];
  if ((old.type === "hash" && next.type === "hash") || (old.type === "zset" && next.type === "zset")) {
    const before = new Map(old.type === "hash" ? old.fields : old.members);
    const after = next.type === "hash" ? next.fields : next.members;
    const kept = new Set(after.map(([name]) => name));
    const changed = after.filter(([name, v]) => before.get(name) !== v);
    const gone = [...before.keys()].filter((name) => !kept.has(name));
    return next.type === "hash"
      ? [...line("HSET", changed.flat()), ...line("HDEL", gone)]
      : [...line("ZADD", changed.flatMap(([member, score]) => [score, member])), ...line("ZREM", gone)];
  }
  if (old.type === "set" && next.type === "set") {
    const before = new Set(old.members);
    const after = new Set(next.members);
    return [...line("SADD", next.members.filter((m) => !before.has(m))), ...line("SREM", old.members.filter((m) => !after.has(m)))];
  }
  if (old.type === "list" && next.type === "list") {
    // Redis cannot remove by position: a shorter list is written again, in one transaction.
    if (next.items.length < old.items.length) {
      return ["MULTI", `DEL ${k}`, ...line("RPUSH", next.items), ...(ttl === null ? [] : [`PEXPIRE ${k} <remaining>`]), "EXEC"];
    }
    const set = old.items.flatMap((item, i) => (next.items[i] === item ? [] : [`LSET ${k} ${i} ${word(next.items[i])}`]));
    return [...set, ...line("RPUSH", next.items.slice(old.items.length))];
  }
  return [];
}

/** Whether leaving would lose something, a value that cannot be saved as it is included. */
export const isDirty = (draft: Draft) => commands(draft).length > 0 || (draft.details.value.type !== "string" && !draft.rows.length);
