import type { KeyValue } from "../../ipc";

/** The time a key has left, in the largest unit that fits, or `null` for no expiry. */
export function timeLeft(seconds: number | null): string | null {
  if (seconds === null) return null;
  if (seconds < 60) return `${seconds} s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)} h`;
  return `${Math.floor(seconds / 86400)} d`;
}

const columns = (pairs: [string, string][]) => {
  const width = Math.min(Math.max(0, ...pairs.map(([name]) => name.length)), 40);
  return pairs.map(([name, value]) => `${name.padEnd(width)}   ${value}`).join("\n");
};

/** Whether it is a string holding a JSON object or array. */
export function isJson(value: KeyValue): boolean {
  if (value.type !== "string" || !/^\s*[[{]/.test(value.value)) return false;
  try {
    JSON.parse(value.value);
    return true;
  } catch {
    return false;
  }
}

/** A value as the keys screen writes it. */
export function valueText(value: KeyValue): string {
  switch (value.type) {
    case "string":
      return value.value;
    case "hash":
      return columns(value.fields);
    case "zset":
      return columns(value.members);
    case "list":
      return value.items.map((item, i) => `${i + 1}) ${item}`).join("\n");
    case "set":
      return value.members.join("\n");
    case "other":
      return "";
  }
}
