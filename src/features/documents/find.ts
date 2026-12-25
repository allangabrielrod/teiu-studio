/** A find as the history, the saved queries and the profiler write it. */
import type { FindQuery } from "../../ipc";

export const noQuery: FindQuery = { filter: "", sort: "", projection: "" };

const parts = ["filter", "sort", "projection"] as const;

/** As `FindQuery::text` in Rust. */
export function findText(database: string, name: string, query: FindQuery) {
  const lines = parts.flatMap((part) => {
    const value = query[part].replace(/[\r\n]/g, " ").trim();
    return value ? [`${part} ${value}`] : [];
  });
  return [`find ${database}.${name}`, ...lines].join("\n");
}

/** `null` when the text is not a find. A database name holds no dot; a collection's may. */
export function parseFind(text: string): { database: string; name: string; query: FindQuery } | null {
  const [first, ...lines] = text.split("\n");
  const found = /^find ([^.]+)\.(.+)$/.exec(first);
  if (!found) return null;
  const query = { ...noQuery };
  for (const line of lines) {
    const part = parts.find((p) => line.startsWith(`${p} `));
    if (!part) return null;
    query[part] = line.slice(part.length + 1);
  }
  return { database: found[1], name: found[2], query };
}
