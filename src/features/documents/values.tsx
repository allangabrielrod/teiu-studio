/** Shows MongoDB's extended JSON as the values it stands for. */
import type { ReactNode } from "react";

type Json = string | number | boolean | null | Json[] | { [key: string]: Json };

/** The document of a text, or `null` when it arrived cut. */
export function read(text: string): Record<string, Json> | null {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

/** A value that extended JSON writes as an object, in the words of the MongoDB shell. */
function special(value: Json): { before: string; text: string; after: string; kind: "s" | "k" } | null {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return null;
  const [key, ...more] = Object.keys(value);
  if (more.length > 0) return null;
  const inner = value[key];
  const wrapped = (before: string) => ({ before: `${before}(`, text: JSON.stringify(inner), after: ")", kind: "s" as const });
  if (key === "$oid") return wrapped("ObjectId");
  if (key === "$date" && typeof inner === "string") return wrapped("ISODate");
  if ((key === "$numberLong" || key === "$numberDecimal" || key === "$numberDouble") && typeof inner === "string") {
    return { before: "", text: inner, after: "", kind: "k" };
  }
  return null;
}

/** The design's class for a value: `s` for text, ids and dates, `k` for the others. */
export function colorOf(value: Json): "s" | "k" | undefined {
  const known = special(value);
  if (known) return known.kind;
  if (typeof value === "string") return "s";
  return value === null || typeof value !== "object" ? "k" : undefined;
}

/** One line of text for a table cell. */
export function cell(value: Json): string {
  const known = special(value);
  if (known) return `${known.before}${known.text}${known.after}`;
  if (typeof value === "string") return value;
  if (Array.isArray(value)) return `[${value.map(cell).join(", ")}]`;
  if (value !== null && typeof value === "object") {
    return `{ ${Object.entries(value).map(([key, inner]) => `${key}: ${cell(inner)}`).join(", ")} }`;
  }
  return String(value);
}

function Value({ value, depth }: { value: Json; depth: number }): ReactNode {
  const known = special(value);
  if (known) return <>{known.before}<span className={known.kind}>{known.text}</span>{known.after}</>;
  if (typeof value === "string") return <span className="s">{JSON.stringify(value)}</span>;
  if (value === null || typeof value !== "object") return <span className="k">{String(value)}</span>;
  if (Array.isArray(value)) {
    return <>[{value.map((inner, i) => <span key={i}>{i > 0 && ", "}<Value value={inner} depth={depth} /></span>)}]</>;
  }
  return <Fields fields={value} depth={depth + 1} />;
}

/** The fields of a document, one to a line, nested ones indented. */
export function Fields({ fields, depth = 0 }: { fields: Record<string, Json>; depth?: number }) {
  return (
    <>
      {Object.entries(fields).map(([key, value]) => (
        <div key={key} style={{ paddingLeft: depth ? 16 : 0 }}>
          {key}: <Value value={value} depth={depth} />
        </div>
      ))}
    </>
  );
}
