/** A document while it is edited in its card: its fields by type, and the text they stand for. */
import { create } from "zustand";

export const TYPES = {
  string: "String",
  int: "Int32",
  double: "Double",
  bool: "Boolean",
  date: "Date",
  oid: "ObjectId",
  null: "Null",
  object: "Object",
  array: "Array",
} as const;

/** `other` is a BSON type with no control of its own: its text is kept as it is. */
export type Type = keyof typeof TYPES | "other";

export interface Field {
  id: number;
  /** The name; unused inside arrays. */
  name: string;
  /** The name it was read with, so that only names typed here are judged. */
  from?: string;
  type: Type;
  value: string;
  children: Field[];
}

export interface Draft {
  /** The connection, database and collection it belongs to. */
  owner: string;
  /** The text the document was read as; absent for a new one. */
  original?: string;
  fields: Field[];
  tab: "fields" | "json";
  /** What is typed in the JSON tab. */
  text: string;
  /** Why that text cannot be read, or `null`. */
  bad: string | null;
}

/** Kept outside the screen, so that leaving it does not lose what was typed. */
export const useDocumentDraft = create<{ draft: Draft | null }>(() => ({ draft: null }));

let ids = 0;
export const field = (name: string, type: Type, value = "", children: Field[] = []): Field => ({ id: ++ids, name, type, value, children });

export const isBranch = (type: Type) => type === "object" || type === "array";

/** Numbers are read as their own text, which tells `12.0` from `12`; keys are marked so that their order holds. */
function parse(text: string): unknown {
  JSON.parse(text);
  const marked = text.replace(/("(?:\\.|[^"\\])*")(\s*:)?|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g, (found, string?: string, colon?: string) => {
    if (!string) return `{"\\u0000n":"${found}"}`;
    return colon === undefined ? string : `"\\u0001${string.slice(1)}${colon}`;
  });
  return JSON.parse(marked);
}

const isObject = (value: unknown): value is Record<string, unknown> => !!value && typeof value === "object" && !Array.isArray(value);
const numberOf = (value: unknown) => (isObject(value) && typeof value["\u0000n"] === "string" ? value["\u0000n"] : null);

/** A marked value written back as it was read. */
function raw(value: unknown): string {
  const number = numberOf(value);
  if (number !== null) return number;
  if (Array.isArray(value)) return `[${value.map(raw).join(", ")}]`;
  if (isObject(value)) return `{ ${Object.entries(value).map(([key, inner]) => `${JSON.stringify(key.slice(1))}: ${raw(inner)}`).join(", ")} }`;
  return JSON.stringify(value);
}

function fieldOf(name: string, value: unknown): Field {
  const made = (type: Type, text = "", children: Field[] = []) => ({ ...field(name, type, text, children), from: name });
  const number = numberOf(value);
  if (number !== null) {
    if (/[.eE]/.test(number)) return made("double", number);
    return Math.abs(Number(number)) <= 2147483647 ? made("int", number) : made("other", number);
  }
  if (typeof value === "string") return made("string", value);
  if (typeof value === "boolean") return made("bool", String(value));
  if (value === null) return made("null");
  if (Array.isArray(value)) return made("array", "", value.map((inner) => fieldOf("", inner)));
  const entries = Object.entries(value as Record<string, unknown>).map(([key, inner]) => [key.slice(1), inner] as const);
  if (entries.length === 1 && entries[0][0].startsWith("$")) {
    const [key, inner] = entries[0];
    if (key === "$oid" && typeof inner === "string") return made("oid", inner);
    if (key === "$date" && typeof inner === "string") return made("date", inner);
    return made("other", raw(value));
  }
  return made("object", "", entries.map(([key, inner]) => fieldOf(key, inner)));
}

/** The fields of a document's text. Throws when it is not a JSON object. */
export function fieldsOf(text: string): Field[] {
  const value = parse(text);
  if (!isObject(value) || numberOf(value) !== null) throw new Error("not an object");
  return fieldOf("", value).children;
}

const INT = /^-?\d+$/;
const DATE = /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:\d\d)$/;
const NUMBER = /^-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?$/;

/** Why the value cannot be saved as its type, or `null`. */
export function invalid({ type, value }: Field): string | null {
  const text = value.trim();
  if (type === "int" && !(INT.test(text) && Math.abs(Number(text)) <= 2147483647)) return "Int32 needs a whole number.";
  if (type === "double" && !(text && Number.isFinite(Number(text)))) return "Double needs a number.";
  if (type === "date" && !(DATE.test(text) && !Number.isNaN(Date.parse(text)))) return "Date needs the form 2026-12-25T10:00:00Z.";
  if (type === "oid" && !/^[0-9a-f]{24}$/i.test(text)) return "ObjectId needs 24 hexadecimal characters.";
  return null;
}

/** The fields of an object whose name cannot be saved. */
export function badNames(fields: Field[]): Set<number> {
  const names = fields.map((f) => f.name);
  return new Set(
    fields
      .filter((f) => names.indexOf(f.name) !== names.lastIndexOf(f.name) || (f.name !== f.from && (f.name === "" || f.name.startsWith("$") || f.name.includes("."))))
      .map((f) => f.id),
  );
}

function fieldsProblem(fields: Field[], named: boolean): string | null {
  if (named) {
    const bad = badNames(fields);
    const first = fields.find((f) => bad.has(f.id));
    if (first) {
      if (first.name === "") return "Field names cannot be empty.";
      return first.name !== first.from && /^\$|\./.test(first.name) ? "Field names cannot start with $ or contain a dot." : "Field names must be unique.";
    }
  }
  for (const f of fields) {
    const found = isBranch(f.type) ? fieldsProblem(f.children, f.type === "object") : invalid(f);
    if (found) return found;
  }
  return null;
}

export const problem = (draft: Draft) => draft.bad ?? fieldsProblem(draft.fields, true);

/** A double keeps its point, which is what makes it one. */
function doubleText(value: string): string {
  const text = value.trim();
  const written = NUMBER.test(text) ? text : String(Number(text));
  return /[.eE]/.test(written) ? written : `${written}.0`;
}

/** A field's value in extended JSON. */
function json(f: Field, indent: string, depth: number): string {
  if (isBranch(f.type)) return block(f.children, f.type === "object", indent, depth);
  switch (f.type) {
    case "string":
      return JSON.stringify(f.value);
    case "int":
      return String(Number(f.value));
    case "double":
      return doubleText(f.value);
    case "date":
      return `{ "$date": ${JSON.stringify(f.value.trim())} }`;
    case "oid":
      return `{ "$oid": ${JSON.stringify(f.value.trim())} }`;
    case "null":
      return "null";
    default:
      return f.value;
  }
}

function block(fields: Field[], named: boolean, indent: string, depth: number): string {
  const [open, close] = named ? ["{", "}"] : ["[", "]"];
  if (!fields.length) return open + close;
  const inner = indent.repeat(depth + 1);
  const lines = fields.map((f) => `${inner}${named ? `${JSON.stringify(f.name)}: ` : ""}${json(f, indent, depth + 1)}`);
  return `${open}\n${lines.join(",\n")}\n${indent.repeat(depth)}${close}`;
}

export const toText = (fields: Field[], indent = "  ") => block(fields, true, indent, 0);

const name = (text: string) => (/^[A-Za-z_$][\w$]*$/.test(text) ? text : JSON.stringify(text));

/** A value as the MongoDB shell writes it. */
export function literal(f: Field): string {
  if (f.type === "object") return f.children.length ? `{ ${f.children.map((c) => `${name(c.name)}: ${literal(c)}`).join(", ")} }` : "{}";
  if (f.type === "array") return `[${f.children.map(literal).join(", ")}]`;
  if (f.type === "oid") return `ObjectId("${f.value.trim()}")`;
  if (f.type === "date") return `ISODate("${f.value.trim()}")`;
  if (f.type === "double") return Number.isInteger(Number(f.value)) ? `Double(${Number(f.value)})` : f.value.trim();
  return json(f, "", 0);
}

const collectionName = (text: string) => (/^[A-Za-z_]\w*$/.test(text) ? `db.${text}` : `db.getCollection(${JSON.stringify(text)})`);

const idOf = (fields: Field[]) => fields.find((f) => f.name === "_id");

/** Whether saving would change anything. */
export function isDirty(draft: Draft): boolean {
  if (draft.bad) return true;
  if (draft.original === undefined) return draft.fields.length > 0;
  return toText(draft.fields) !== toText(fieldsOf(draft.original));
}

/** What saving runs, in the shell's words; empty when there is nothing to run. */
export function command(draft: Draft, collection: string): string {
  if (draft.bad || !isDirty(draft) && draft.original !== undefined) return "";
  const document = `{\n${draft.fields.map((f) => `  ${name(f.name)}: ${literal(f)}`).join(",\n")}\n}`;
  if (draft.original === undefined) return `${collectionName(collection)}.insertOne(${draft.fields.length ? document : "{}"})`;
  const id = idOf(fieldsOf(draft.original));
  return `${collectionName(collection)}.replaceOne({ _id: ${id ? literal(id) : "null"} }, ${document})`;
}

export function deleteCommand(original: string, collection: string): string {
  const id = idOf(fieldsOf(original));
  return `${collectionName(collection)}.deleteOne({ _id: ${id ? literal(id) : "null"} })`;
}

/** The draft with what was typed in the JSON tab. */
export function typed(draft: Draft, text: string): Draft {
  let fields: Field[];
  try {
    fields = fieldsOf(text);
  } catch (error) {
    return { ...draft, text, bad: (error as Error).message === "not an object" ? "A document must be a JSON object." : "Invalid JSON" };
  }
  if (draft.original !== undefined) {
    const before = idOf(fieldsOf(draft.original));
    const after = idOf(fields);
    if (before && (!after || literal(after) !== literal(before))) return { ...draft, text, bad: "_id cannot be changed." };
  }
  return { ...draft, text, fields, bad: null };
}
