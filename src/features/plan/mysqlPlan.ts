/** Turns MySQL's `EXPLAIN FORMAT=JSON` output, version 2, into the steps shown. */

import { translate } from "../../i18n";
import type { Plan, Step } from "./plan";

type Translate = (key: string, ...args: (string | number)[]) => string;

export interface MysqlNode {
  operation?: string;
  access_type?: string;
  index_access_type?: string;
  join_algorithm?: string;
  covering?: boolean;
  heading?: string;
  alias?: string;
  table_name?: string;
  schema_name?: string;
  condition?: string;
  estimated_rows?: number | null;
  actual_rows?: number | null;
  actual_loops?: number | null;
  actual_last_row_ms?: number | null;
  inputs?: MysqlNode[];
  inputs_from_select_list?: MysqlNode[];
}

/** What the driver sends: `estimated` says why the plan was not measured. */
export interface MysqlExplain {
  mysql: { estimated: "write" | "refused" | null; root: MysqlNode };
}

export const isMysqlPlan = (json: unknown): json is MysqlExplain => typeof json === "object" && json !== null && "mysql" in json;

const childrenOf = (node: MysqlNode) => [...(node.inputs ?? []), ...(node.inputs_from_select_list ?? [])];

function noteOf(node: MysqlNode, measured: boolean): string {
  if (measured && !node.actual_loops) return "This step never ran.";
  switch (node.access_type) {
    case "table":
      return "Reads the whole table.";
    case "index":
      if (node.index_access_type === "index_scan") return "Reads the whole index.";
      return node.covering ? "Answers from the index, rarely reading the table." : "Uses an index to find the rows, then reads them from the table.";
    case "filter":
      return "Keeps the rows that match the condition.";
    case "join":
      return node.join_algorithm === "hash" ? "Builds a hash of one side, then probes it with the other." : "For each row on one side, looks for matches on the other.";
    case "sort":
      return "Sorts the rows before passing them on.";
    case "limit":
      return "Stops after the rows that were asked for.";
    case "aggregate":
    case "temp_table_aggregate":
      return "Summarizes rows, for example to count or add them.";
    case "materialize":
      return "Stores rows in a temporary table.";
    case "stream":
      return "Passes the rows on.";
    case "insert_values":
    case "delete_rows":
    case "delete":
    case "update":
      return "Writes the changes to the table.";
    default:
      return "A step of the plan.";
  }
}

/** `Filter: (t.a = 1)` and `Index lookup on t using a (a=1)` are a name and its details. */
function split(operation: string): [string, string] {
  const colon = operation.indexOf(": ");
  const paren = operation.indexOf(" (");
  if (colon >= 0 && (paren < 0 || colon < paren)) return [operation.slice(0, colon), operation.slice(colon + 2)];
  if (paren >= 0 && operation.endsWith(")")) return [operation.slice(0, paren), operation.slice(paren + 2, -1)];
  return [operation, ""];
}

const MIN_DISCARDED = 1000;
const identifier = String.raw`(?:\x60(?:[^\x60]|\x60\x60)+\x60|[A-Za-z_$][A-Za-z0-9_$]*)`;
const literal = String.raw`(?:'(?:[^'\\]|\\.|'')*'|-?\d+(?:\.\d+)?|true|false)`;
/** `table.column = value`, as MySQL prints it. */
const comparison = new RegExp(String.raw`^\((${identifier})\.(${identifier}) (=|<|>|<=|>=) ${literal}\)$`);

const bare = (name: string) => (name.startsWith("`") ? name.slice(1, -1).replace(/``/g, "`") : name);
const quoted = (name: string) => `\`${name.replace(/`/g, "``")}\``;

/** The columns of equalities joined by `and`, or of one range, on `table`; otherwise null. */
function filteredColumns(condition: string, table: string): string[] | null {
  const single = comparison.exec(condition);
  // A literal holding " and " breaks a part apart, which then matches nothing.
  const parts = single ? [single] : condition.slice(1, -1).split(" and ").map((part) => comparison.exec(part));
  if (!single && (parts.length < 2 || parts.some((part) => part?.[3] !== "="))) return null;
  if (parts.some((part) => bare(part![1]) !== table)) return null;
  return [...new Set(parts.map((part) => bare(part![2])))];
}

/**
 * An index for a measured table scan that reads many rows to keep few, or null
 * when the filter is not fully understood.
 */
export function suggestMysqlIndex(node: MysqlNode): string | null {
  const scan = node.inputs?.[0];
  if (node.access_type !== "filter" || node.inputs?.length !== 1 || scan?.access_type !== "table") return null;
  const { table_name: table, schema_name: schema } = scan;
  if (!node.condition || !table || !schema || ["mysql", "sys", "information_schema", "performance_schema"].includes(schema)) return null;
  const read = (scan.actual_rows ?? 0) * (scan.actual_loops ?? 0);
  const kept = (node.actual_rows ?? 0) * (node.actual_loops ?? 0);
  if (read - kept < MIN_DISCARDED || read - kept < kept * 9) return null;
  const columns = filteredColumns(node.condition, scan.alias ?? table);
  // MySQL wants the index named, in 64 characters at most.
  return columns && `CREATE INDEX ${quoted(`idx_${table}_${columns.join("_")}`.slice(0, 64))} ON ${quoted(schema)}.${quoted(table)} (${columns.map(quoted).join(", ")});`;
}

/** `t` words what the steps say about themselves; MySQL's own names stay. */
export function parseMysqlPlan({ mysql }: MysqlExplain, t: Translate = (key, ...args) => translate("en-US", key, ...args)): Plan {
  const measured = !mysql.estimated;
  const steps: Step[] = [];

  /** Adds `node` and what is under it, and returns its time with them. */
  const walk = (node: MysqlNode, depth: number): number => {
    const [name, details] = split(node.operation ?? "");
    const info = [details, /^Select #/.test(node.heading ?? "") && node.heading].filter(Boolean).join(" · ");
    const rows = node.estimated_rows;
    const step: Step = {
      name,
      info,
      depth,
      ms: 0,
      share: 0,
      note: noteOf(node, measured),
      rows: measured || rows == null ? undefined : t("about {0} rows", Math.round(rows)),
      suggestion: measured ? suggestMysqlIndex(node) : null,
    };
    steps.push(step);
    const children = childrenOf(node).reduce((sum, child) => sum + walk(child, depth + 1), 0);
    // Times are averages per loop, with the steps under it.
    const own = (node.actual_last_row_ms ?? 0) * (node.actual_loops ?? 0);
    const inclusive = Math.max(own, children);
    step.ms = inclusive - children;
    return inclusive;
  };

  const totalMs = walk(mysql.root, 0);
  for (const step of steps) step.share = totalMs > 0 ? Math.min(100, Math.round((step.ms / totalMs) * 100)) : 0;
  return { totalMs, steps, estimated: mysql.estimated ?? undefined };
}
