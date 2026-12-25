/** Turns PostgreSQL's `EXPLAIN (ANALYZE, VERBOSE, FORMAT JSON)` output into the steps shown. */

import { translate } from "../../i18n";

type Translate = (key: string, ...args: (string | number)[]) => string;

export interface PlanNode {
  "Node Type": string;
  "Actual Total Time"?: number;
  "Actual Loops"?: number;
  "Actual Rows"?: number;
  "Rows Removed by Filter"?: number;
  "Workers Launched"?: number;
  "Relation Name"?: string;
  Schema?: string;
  "Index Name"?: string;
  "Join Type"?: string;
  Operation?: string;
  "Index Cond"?: string;
  "Hash Cond"?: string;
  "Merge Cond"?: string;
  "Join Filter"?: string;
  Filter?: string;
  "Sort Key"?: string[];
  "Sort Space Type"?: string;
  Plans?: PlanNode[];
}

export interface Step {
  name: string;
  info: string;
  depth: number;
  /** Time spent in this step, without the steps under it. */
  ms: number;
  /** Percentage of the total time. */
  share: number;
  /** An English key for `t()`. */
  note: string;
  /** PostgreSQL's step, to suggest an index from. */
  node?: PlanNode;
  /** The index suggested by an engine that works it out with the step. */
  suggestion?: string | null;
  /** The rows expected, of a step that was not measured. */
  rows?: string;
}

export interface Plan {
  totalMs: number;
  steps: Step[];
  /** Why the plan was estimated instead of measured; unset for a measured one. */
  estimated?: "write" | "refused" | "privilege";
}

const notes: Record<string, string> = {
  "Seq Scan": "Reads the whole table.",
  "Index Scan": "Uses an index to find the rows, then reads them from the table.",
  "Index Only Scan": "Answers from the index, rarely reading the table.",
  "Bitmap Index Scan": "Uses an index to mark where matching rows are.",
  "Bitmap Heap Scan": "Reads the table pages marked by an index.",
  "Nested Loop": "For each row on one side, looks for matches on the other.",
  "Hash Join": "Builds a hash of one side, then probes it with the other.",
  Hash: "Builds a hash table in memory for a join.",
  "Merge Join": "Walks two sorted inputs side by side.",
  Sort: "Sorts the rows before passing them on.",
  "Incremental Sort": "Sorts the rows before passing them on.",
  Limit: "Stops after the rows that were asked for.",
  Aggregate: "Summarizes rows, for example to count or add them.",
  ModifyTable: "Writes the changes to the table.",
  Gather: "Collects rows from parallel workers.",
  "Gather Merge": "Collects rows from parallel workers.",
  "CTE Scan": "Reads the result of a subquery.",
  "Subquery Scan": "Reads the result of a subquery.",
};

function noteOf(node: PlanNode): string {
  if (node["Actual Loops"] === 0) return "This step never ran.";
  if (node["Node Type"] === "Seq Scan" && node.Filter) return "Reads the whole table and keeps the rows that match the filter.";
  if (node["Sort Space Type"] === "Disk") return "Sorts the rows on disk, because they did not fit in memory.";
  return notes[node["Node Type"]] ?? "A step of the plan.";
}

function nameOf(node: PlanNode): string {
  const type = node["Node Type"] === "ModifyTable" ? (node.Operation ?? "ModifyTable") : node["Node Type"];
  const join = node["Join Type"] && node["Join Type"] !== "Inner" ? ` (${node["Join Type"]})` : "";
  const relation = node["Relation Name"] ? ` on ${node["Relation Name"]}` : "";
  return `${type}${join}${relation}`;
}

const bare = (condition: string) => (condition.startsWith("(") && condition.endsWith(")") ? condition.slice(1, -1) : condition);

function infoOf(node: PlanNode, t: Translate): string {
  const condition = node["Hash Cond"] ?? node["Merge Cond"] ?? node["Index Cond"] ?? node["Join Filter"];
  return [
    node["Index Name"],
    condition && bare(condition),
    node.Filter && t("filter {0}", bare(node.Filter)),
    node["Sort Key"] && t("by {0}", node["Sort Key"].join(", ")),
    node["Node Type"] === "Limit" && t("{0} rows", node["Actual Rows"] ?? 0),
  ].filter(Boolean).join(" · ");
}

/** `t` words what the steps say about themselves; PostgreSQL's own names stay. */
export function parsePlan(json: unknown, t: Translate = (key, ...args) => translate("en-US", key, ...args)): Plan {
  const [root] = json as { Plan: PlanNode; "Execution Time": number }[];
  const totalMs = root["Execution Time"];
  const steps: Step[] = [];

  /** Adds `node` and what is under it, and returns its time with them. */
  const walk = (node: PlanNode, depth: number, processes: number): number => {
    const step: Step = { name: nameOf(node), info: infoOf(node, t), depth, ms: 0, share: 0, note: noteOf(node), node };
    steps.push(step);
    // Times are averages per loop. Loops of parallel processes overlap on the clock.
    const inclusive = ((node["Actual Total Time"] ?? 0) * (node["Actual Loops"] ?? 0)) / processes;
    const below = node["Workers Launched"] === undefined ? processes : node["Workers Launched"] + 1;
    const children = (node.Plans ?? []).reduce((sum, child) => sum + walk(child, depth + 1, below), 0);
    step.ms = Math.max(0, inclusive - children);
    step.share = totalMs > 0 ? Math.min(100, Math.round((step.ms / totalMs) * 100)) : 0;
    return inclusive;
  };

  walk(root.Plan, 0, 1);
  return { totalMs, steps };
}

const MIN_DISCARDED = 1000;
const identifier = String.raw`(?:"(?:[^"]|"")+"|[a-z_][a-z0-9_$]*)`;
const literal = String.raw`(?:'(?:[^']|'')*'(?:::[a-z_][a-z0-9_ ]*)?|-?\d+(?:\.\d+)?|true|false)`;
/** `column = value`, as PostgreSQL prints it, possibly qualified or cast to text. */
const comparison = new RegExp(
  String.raw`^\((?:\((?:${identifier}\.)?(${identifier})\)::text|(?:${identifier}\.)?(${identifier})) (=|<|>|<=|>=) ${literal}\)$`,
);

/** The columns of a filter made of equalities joined by AND, or of one range; otherwise null. */
function filteredColumns(filter: string): string[] | null {
  const single = comparison.exec(filter);
  if (single) return [single[1] ?? single[2]];
  // A literal holding " AND " breaks a part apart, which then matches nothing.
  const parts = filter.slice(1, -1).split(" AND ").map((part) => comparison.exec(part));
  if (parts.length < 2 || parts.some((part) => part?.[3] !== "=")) return null;
  return [...new Set(parts.map((part) => part![1] ?? part![2]))];
}

const quoted = (name: string) => `"${name.replace(/"/g, '""')}"`;

/**
 * An index for a sequential scan that reads many rows to keep few. It answers
 * only for filters it fully understands, and null when unsure.
 */
export function suggestIndex(node: PlanNode): string | null {
  const { Filter: filter, "Relation Name": table, Schema: schema } = node;
  if (node["Node Type"] !== "Seq Scan" || !filter || !table || !schema || schema.startsWith("pg_")) return null;
  const loops = node["Actual Loops"] ?? 0;
  const removed = (node["Rows Removed by Filter"] ?? 0) * loops;
  const kept = (node["Actual Rows"] ?? 0) * loops;
  if (removed < MIN_DISCARDED || removed < kept * 9) return null;
  const columns = filteredColumns(filter);
  return columns && `CREATE INDEX ON ${quoted(schema)}.${quoted(table)} (${columns.join(", ")});`;
}
