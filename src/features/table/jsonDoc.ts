/**
 * A JSON document kept as its tokens, so editing one value rewrites no other: JSON.parse would
 * round large numbers, turn 1.50 into 1.5, move integer-like keys first and drop repeated keys.
 */
export type JsonNode =
  | { type: "object"; entries: JsonEntry[] }
  | { type: "array"; items: JsonNode[] }
  | { type: "scalar"; raw: string };

/** `raw` is the key as written, quotes included. */
export interface JsonEntry {
  raw: string;
  value: JsonNode;
}

/** The position of each child on the way to a node, so that repeated keys stay apart. */
export type JsonPath = number[];

export const TOKEN = /"[^"\\]*(?:\\.[^"\\]*)*"|[{}[\],:]|[^\s{}[\],:"]+/g;

export const keyName = (entry: JsonEntry): string => JSON.parse(entry.raw);

/** Why the text is not JSON, or null when it is. */
export function jsonError(text: string): string | null {
  try {
    JSON.parse(text);
    return null;
  } catch (error) {
    return (error as Error).message;
  }
}

/** Only for text that `jsonError` accepts. */
export function parseJson(text: string): JsonNode {
  const tokens = text.match(TOKEN)!;
  let at = 0;
  const read = (): JsonNode => {
    const token = tokens[at++];
    if (token !== "{" && token !== "[") return { type: "scalar", raw: token };
    const close = token === "{" ? "}" : "]";
    const entries: JsonEntry[] = [];
    const items: JsonNode[] = [];
    while (tokens[at] !== close) {
      if (token === "{") {
        const raw = tokens[at];
        at += 2; // The key and the colon.
        entries.push({ raw, value: read() });
      } else items.push(read());
      if (tokens[at] === ",") at++;
    }
    at++;
    return token === "{" ? { type: "object", entries } : { type: "array", items };
  };
  return read();
}

export function writeJson(node: JsonNode, indent = false, depth = 0): string {
  if (node.type === "scalar") return node.raw;
  const [open, close] = node.type === "object" ? ["{", "}"] : ["[", "]"];
  const parts =
    node.type === "object"
      ? node.entries.map((e) => `${e.raw}:${indent ? " " : ""}${writeJson(e.value, indent, depth + 1)}`)
      : node.items.map((item) => writeJson(item, indent, depth + 1));
  if (!indent || !parts.length) return `${open}${parts.join(",")}${close}`;
  const line = `\n${"  ".repeat(depth + 1)}`;
  return `${open}${line}${parts.join(`,${line}`)}\n${"  ".repeat(depth)}${close}`;
}

export const childrenOf = (node: JsonNode): JsonNode[] =>
  node.type === "object" ? node.entries.map((e) => e.value) : node.type === "array" ? node.items : [];

export const nodeAt = (root: JsonNode, path: JsonPath): JsonNode => path.reduce((node, i) => childrenOf(node)[i], root);

/** A copy of the document with the node at `path` rewritten. */
function update(root: JsonNode, path: JsonPath, change: (node: JsonNode) => JsonNode): JsonNode {
  if (!path.length) return change(root);
  const [i, ...rest] = path;
  if (root.type === "object") return { ...root, entries: root.entries.map((e, n) => (n === i ? { ...e, value: update(e.value, rest, change) } : e)) };
  if (root.type === "array") return { ...root, items: root.items.map((item, n) => (n === i ? update(item, rest, change) : item)) };
  return root;
}

export const setNode = (root: JsonNode, path: JsonPath, value: JsonNode) => update(root, path, () => value);

/** What was typed for a value: JSON when it reads as JSON, a text otherwise. */
export const typedValue = (text: string): JsonNode =>
  parseJson(jsonError(text) === null ? text : JSON.stringify(text));

export function removeNode(root: JsonNode, path: JsonPath): JsonNode {
  const last = path[path.length - 1];
  return update(root, path.slice(0, -1), (parent) => {
    if (parent.type === "object") return { ...parent, entries: parent.entries.filter((_, i) => i !== last) };
    if (parent.type === "array") return { ...parent, items: parent.items.filter((_, i) => i !== last) };
    return parent;
  });
}

/** Adds `null` at the end of an object, under a key it does not have yet, or of an array. */
export function addChild(root: JsonNode, path: JsonPath): { root: JsonNode; path: JsonPath } {
  const value: JsonNode = { type: "scalar", raw: "null" };
  const parent = nodeAt(root, path);
  const next = update(root, path, (node) => {
    if (node.type === "array") return { ...node, items: [...node.items, value] };
    if (node.type !== "object") return node;
    const names = new Set(node.entries.map(keyName));
    let name = "new_key";
    for (let n = 2; names.has(name); n++) name = `new_key_${n}`;
    return { ...node, entries: [...node.entries, { raw: JSON.stringify(name), value }] };
  });
  return { root: next, path: [...path, childrenOf(parent).length] };
}

/** Renames a key in place. `taken` when its object already has that name. */
export function renameKey(root: JsonNode, path: JsonPath, name: string): JsonNode | "empty" | "taken" {
  const last = path[path.length - 1];
  const parent = nodeAt(root, path.slice(0, -1));
  if (parent.type !== "object" || keyName(parent.entries[last]) === name) return root;
  if (!name) return "empty";
  if (parent.entries.some((e) => keyName(e) === name)) return "taken";
  return update(root, path.slice(0, -1), () => ({
    ...parent,
    entries: parent.entries.map((e, i) => (i === last ? { ...e, raw: JSON.stringify(name) } : e)),
  }));
}

/**
 * The value to keep for the text of the editor. A document that says the same as the loaded
 * value, or as the pending one, keeps that text, so nothing is changed by looking.
 */
export function savedJson(draft: string, ...known: (string | null | undefined)[]): string {
  const compact = writeJson(parseJson(draft));
  const same = known.find((text) => typeof text === "string" && jsonError(text) === null && writeJson(parseJson(text)) === compact);
  return same ?? compact;
}

const bare = /^[a-z_][a-z0-9_]*$/;

/** The expression that reads the node at `path` from the column, for the engines that have one. */
export function sqlPath(engine: string, column: string, root: JsonNode, path: JsonPath): string | null {
  if (engine !== "postgres" && engine !== "mysql") return null;
  const steps: (string | number)[] = [];
  let node = root;
  for (const i of path) {
    steps.push(node.type === "object" ? keyName(node.entries[i]) : i);
    node = childrenOf(node)[i];
  }
  const quote = engine === "mysql" ? "`" : '"';
  const name = bare.test(column) ? column : `${quote}${column.split(quote).join(quote + quote)}${quote}`;
  const text = (value: string) => `'${(engine === "mysql" ? value.replace(/\\/g, "\\\\") : value).replace(/'/g, "''")}'`;
  const scalar = node.type === "scalar";
  if (engine === "mysql") {
    const json = steps.map((s) => (typeof s === "number" ? `[${s}]` : bare.test(s) ? `.${s}` : `.${JSON.stringify(s)}`)).join("");
    return `${name}${scalar ? "->>" : "->"}${text(`$${json}`)}`;
  }
  return name + steps.map((s, i) => `${scalar && i === steps.length - 1 ? "->>" : "->"}${typeof s === "number" ? s : text(s)}`).join("");
}
