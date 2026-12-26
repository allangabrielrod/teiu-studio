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
  /** The row the editor opens on, when not the first. */
  focus?: number;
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
export const word = (text: string) => (/^[^\s"'\\]+$/.test(text) ? text : `"${text.replace(/"/g, '\\"').replace(/\n/g, "\\n").replace(/\r/g, "\\r").replace(/\t/g, "\\t")}"`);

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

export type NewType = Editable["type"];

/** What the New key dialog holds. */
export interface NewKey {
  name: string;
  type: NewType;
  ttl: string;
  text: string;
  rows: Row[];
}

const filled = ({ rows }: NewKey) => rows.filter((r) => r.a !== "");

/** What is wrong with what was typed. A form left empty is not wrong, only not ready. */
export function newProblem(form: NewKey, taken: string[]): string | null {
  const { type, rows } = form;
  if (taken.includes(form.name)) return "A key with this name already exists.";
  if (form.ttl.trim() && !/^[1-9]\d{0,8}$/.test(form.ttl.trim())) return "Expiry must be a whole number of seconds.";
  if (type === "string") return null;
  if (rows.some((r) => r.a === "" && r.b !== "")) return type === "hash" ? "Field names cannot be empty." : "Members cannot be empty.";
  const names = filled(form).map((r) => r.a);
  if (type !== "list" && new Set(names).size !== names.length) return type === "hash" ? "Field names must be unique." : "Members must be unique.";
  if (type === "zset" && filled(form).some((r) => !isScore(r.b))) return "Scores must be numbers.";
  return null;
}

export const isReady = (form: NewKey, taken: string[]) =>
  !newProblem(form, taken) && form.name !== "" && (form.type === "string" ? form.text !== "" : filled(form).length > 0);

export function newValue(form: NewKey): Editable {
  const rows = filled(form);
  const pairs = rows.map((r): [string, string] => [r.a, r.b]);
  switch (form.type) {
    case "string":
      return { type: "string", value: form.text };
    case "hash":
      return { type: "hash", fields: pairs };
    case "zset":
      return { type: "zset", members: pairs.map(([member, score]) => [member, score.trim()]) };
    case "list":
      return { type: "list", items: rows.map((r) => r.a) };
    case "set":
      return { type: "set", members: rows.map((r) => r.a) };
  }
}

/** The commands that have the effect of creating the key. */
export function newCommands(form: NewKey): string[] {
  const key = word(form.name);
  const ttl = form.ttl.trim();
  const value = newValue(form);
  if (value.type === "string") return [`SET ${key} ${word(value.value)}${ttl ? ` EX ${ttl}` : ""} NX`];
  const words =
    value.type === "hash" ? ["HSET", ...value.fields.flat()]
    : value.type === "zset" ? ["ZADD", ...value.members.flatMap(([member, score]) => [score, member])]
    : value.type === "list" ? ["RPUSH", ...value.items]
    : ["SADD", ...value.members];
  const [name, ...rest] = words;
  const body = `${name} ${key} ${rest.map(word).join(" ")}`;
  return ttl ? ["MULTI", body, `EXPIRE ${key} ${ttl}`, "EXEC"] : [body];
}
