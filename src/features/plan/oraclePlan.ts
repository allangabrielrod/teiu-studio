/** Turns the rows of Oracle's plan table, estimated or measured, into the steps shown. */

import { translate } from "../../i18n";
import type { Plan, Step } from "./plan";

type Translate = (key: string, ...args: (string | number)[]) => string;

export interface OracleStep {
  depth: number;
  operation: string | null;
  options: string | null;
  owner: string | null;
  object: string | null;
  access: string | null;
  filter: string | null;
  /** Rows the optimizer expects. */
  rows: number | null;
  /** Microseconds, with the steps under it. */
  elapsedUs: number | null;
  actualRows: number | null;
  starts: number | null;
  /** Rows of the table, by its statistics. */
  tableRows: number | null;
}

/** What the driver sends: `estimated` says why the plan was not measured. */
export interface OracleExplain {
  oracle: { estimated: "write" | "refused" | "privilege" | null; steps: OracleStep[] };
}

export const isOraclePlan = (json: unknown): json is OracleExplain => typeof json === "object" && json !== null && "oracle" in json;

const notes: Record<string, string> = {
  "TABLE ACCESS FULL": "Reads the whole table.",
  "TABLE ACCESS BY INDEX ROWID": "Reads from the table the rows the index found.",
  "TABLE ACCESS BY INDEX ROWID BATCHED": "Reads from the table the rows the index found.",
  "INDEX UNIQUE SCAN": "Uses an index to find the rows.",
  "INDEX RANGE SCAN": "Uses an index to find the rows.",
  "INDEX SKIP SCAN": "Uses an index to find the rows.",
  "INDEX FULL SCAN": "Reads the whole index.",
  "INDEX FAST FULL SCAN": "Reads the whole index.",
  "NESTED LOOPS": "For each row on one side, looks for matches on the other.",
  "HASH JOIN": "Builds a hash of one side, then probes it with the other.",
  "MERGE JOIN": "Walks two sorted inputs side by side.",
  "SORT ORDER BY": "Sorts the rows before passing them on.",
  "SORT JOIN": "Sorts the rows before passing them on.",
  "SORT AGGREGATE": "Summarizes rows, for example to count or add them.",
  "SORT GROUP BY": "Summarizes rows, for example to count or add them.",
  "HASH GROUP BY": "Summarizes rows, for example to count or add them.",
  "COUNT STOPKEY": "Stops after the rows that were asked for.",
  FILTER: "Keeps the rows that match the condition.",
  "PX COORDINATOR": "Collects rows from parallel workers.",
  "INSERT STATEMENT": "Writes the changes to the table.",
  "UPDATE STATEMENT": "Writes the changes to the table.",
  "DELETE STATEMENT": "Writes the changes to the table.",
  "MERGE STATEMENT": "Writes the changes to the table.",
  UPDATE: "Writes the changes to the table.",
  DELETE: "Writes the changes to the table.",
  MERGE: "Writes the changes to the table.",
  "LOAD TABLE CONVENTIONAL": "Writes the changes to the table.",
};

const MIN_DISCARDED = 1000;
const column = String.raw`(?:"(?:[^"]+)"\.)?"([^"]+)"`;
const literal = String.raw`(?:'(?:[^']|'')*'|-?\d+(?:\.\d+)?)`;
const comparison = new RegExp(String.raw`^${column}(=|<|>|<=|>=)${literal}$`);

/** The columns of a filter of equalities joined by AND, or of one range; otherwise null. */
function filteredColumns(filter: string): string[] | null {
  const single = comparison.exec(filter);
  if (single) return [single[1]];
  if (!filter.startsWith("(") || !filter.endsWith(")")) return null;
  // A literal holding " AND " breaks a part apart, which then matches nothing.
  const parts = filter.slice(1, -1).split(" AND ").map((part) => comparison.exec(part));
  if (parts.length < 2 || parts.some((part) => part?.[2] !== "=")) return null;
  return [...new Set(parts.map((part) => part![1]))];
}

const quoted = (name: string) => `"${name.replace(/"/g, "")}"`;

/**
 * An index for a measured full scan that reads many rows to keep few, judged by
 * the table's statistics. It answers only for filters it fully understands.
 */
function suggestion(step: OracleStep): string | null {
  const { operation, options, owner, object, filter, tableRows, actualRows, starts } = step;
  if (operation !== "TABLE ACCESS" || options !== "FULL" || !owner || !object || !filter) return null;
  if (starts !== 1 || tableRows === null || actualRows === null) return null;
  const removed = tableRows - actualRows;
  if (removed < MIN_DISCARDED || removed < actualRows * 9) return null;
  const columns = filteredColumns(filter);
  if (!columns) return null;
  return `CREATE INDEX ${quoted(`IDX_${object}_${columns.join("_")}`.slice(0, 128))} ON ${quoted(owner)}.${quoted(object)} (${columns.map(quoted).join(", ")});`;
}

/** `t` words what the steps say about themselves; Oracle's own names stay. */
export function parseOraclePlan({ oracle }: OracleExplain, t: Translate = (key, ...args) => translate("en-US", key, ...args)): Plan {
  const measured = !oracle.estimated;
  const totalMs = measured ? (oracle.steps[0]?.elapsedUs ?? 0) / 1000 : 0;
  const steps: Step[] = oracle.steps.map((step, at) => {
    const operation = [step.operation, step.options].filter(Boolean).join(" ");
    let under = 0;
    for (let i = at + 1; i < oracle.steps.length && oracle.steps[i].depth > step.depth; i++) {
      if (oracle.steps[i].depth === step.depth + 1) under += oracle.steps[i].elapsedUs ?? 0;
    }
    const ms = measured ? Math.max(0, (step.elapsedUs ?? 0) - under) / 1000 : 0;
    return {
      name: step.object ? `${operation} on ${step.object}` : operation,
      info: [step.access, step.filter && t("filter {0}", step.filter)].filter(Boolean).join(" · "),
      depth: step.depth,
      ms,
      share: totalMs > 0 ? Math.min(100, Math.round((ms / totalMs) * 100)) : 0,
      note: measured && step.starts === 0 ? "This step never ran." : (notes[operation] ?? "A step of the plan."),
      rows: measured ? undefined : step.rows === null ? "" : t("about {0} rows", step.rows),
      suggestion: measured ? suggestion(step) : null,
    };
  });
  return { totalMs, steps, estimated: oracle.estimated ?? undefined };
}
