/** Turns SQL Server's XML showplan, estimated or actual, into the steps shown. */

import { translate } from "../../i18n";
import type { Plan, Step } from "./plan";

type Translate = (key: string, ...args: (string | number)[]) => string;

/** What the driver sends: `estimated` says why the plan was not measured. */
export interface SqlServerExplain {
  sqlserver: { estimated: "write" | null; xml: string | null };
}

export const isSqlServerPlan = (json: unknown): json is SqlServerExplain => typeof json === "object" && json !== null && "sqlserver" in json;

const notes: Record<string, string> = {
  "Table Scan": "Reads the whole table.",
  "Clustered Index Scan": "Reads the whole table.",
  "Index Scan": "Reads the whole index.",
  "Index Seek": "Uses an index to find the rows, then reads them from the table.",
  "Clustered Index Seek": "Uses an index to find the rows, then reads them from the table.",
  "Key Lookup": "Reads from the table the columns the index does not have, one row at a time.",
  "RID Lookup": "Reads from the table the columns the index does not have, one row at a time.",
  "Nested Loops": "For each row on one side, looks for matches on the other.",
  "Merge Join": "Walks two sorted inputs side by side.",
  Sort: "Sorts the rows before passing them on.",
  Top: "Stops after the rows that were asked for.",
  "Stream Aggregate": "Summarizes rows, for example to count or add them.",
  Filter: "Keeps the rows that match the condition.",
  Parallelism: "Collects rows from parallel workers.",
  "Table Spool": "Stores rows in a temporary table.",
  "Table Insert": "Writes the changes to the table.",
  "Table Update": "Writes the changes to the table.",
  "Table Delete": "Writes the changes to the table.",
  "Table Merge": "Writes the changes to the table.",
  "Clustered Index Insert": "Writes the changes to the table.",
  "Clustered Index Update": "Writes the changes to the table.",
  "Clustered Index Delete": "Writes the changes to the table.",
  "Clustered Index Merge": "Writes the changes to the table.",
};

const elements = (of: Element | Document, name: string) => Array.from(of.getElementsByTagName(name));
const number = (of: Element | undefined, name: string) => Number(of?.getAttribute(name) ?? 0);

/** The elements called `name` that belong to `of` itself, not to a step under it. */
function own(of: Element, name: string): Element[] {
  return elements(of, name).filter((element) => {
    for (let up = element.parentElement; up && up !== of; up = up.parentElement) if (up.tagName === "RelOp") return false;
    return true;
  });
}

const bare = (name: string) => name.replace(/^\[|\]$/g, "").replace(/\]\]/g, "]");
/** `[db].[schema].[table].[column]` without the database and schema. */
const short = (condition: string) => condition.replace(/\[(?:[^\]]|\]\])*\]\.\[(?:[^\]]|\]\])*\]\.(?=\[)/g, "");

function noteOf(physical: string, logical: string): string {
  if (physical === "Hash Match") return logical.includes("Join") ? "Builds a hash of one side, then probes it with the other." : "Summarizes rows, for example to count or add them.";
  return notes[physical] ?? "A step of the plan.";
}

/** The index SQL Server itself says the statement misses, with the table it is for. */
function missingIndex(document: Document): { table: string; sql: string } | null {
  const groups = elements(document, "MissingIndexGroup").sort((a, b) => number(b, "Impact") - number(a, "Impact"));
  const index = groups[0] && elements(groups[0], "MissingIndex")[0];
  if (!index) return null;
  const columns = (...usage: string[]) =>
    usage.flatMap((wanted) => elements(index, "ColumnGroup").filter((g) => g.getAttribute("Usage") === wanted)).flatMap((g) => elements(g, "Column").map((c) => c.getAttribute("Name") ?? ""));
  const keys = columns("EQUALITY", "INEQUALITY");
  const included = columns("INCLUDE");
  if (!keys.length) return null;
  const [schema, table] = [index.getAttribute("Schema") ?? "", index.getAttribute("Table") ?? ""];
  const name = `idx_${bare(table)}_${keys.map(bare).join("_")}`.slice(0, 128);
  const include = included.length ? ` INCLUDE (${included.join(", ")})` : "";
  return { table, sql: `CREATE INDEX [${name.replace(/\]/g, "]]")}] ON ${schema}.${table} (${keys.join(", ")})${include};` };
}

/** `t` words what the steps say about themselves; SQL Server's own names stay. */
export function parseSqlServerPlan({ sqlserver }: SqlServerExplain, t: Translate = (key, ...args) => translate("en-US", key, ...args)): Plan {
  const measured = !sqlserver.estimated;
  const document = new DOMParser().parseFromString(sqlserver.xml ?? "<ShowPlanXML/>", "application/xml");
  const steps: Step[] = [];
  const tables: string[] = [];

  /** Adds the operator and what is under it, and returns its time with them. */
  const walk = (operator: Element, depth: number): number => {
    const object = own(operator, "Object")[0];
    const lookup = own(operator, "IndexScan").some((e) => ["1", "true"].includes(e.getAttribute("Lookup") ?? ""));
    const physical = lookup ? "Key Lookup" : (operator.getAttribute("PhysicalOp") ?? "");
    const table = object?.getAttribute("Table") ?? "";
    const index = object?.getAttribute("Index") ?? "";
    const predicate = own(operator, "Predicate")[0]?.getElementsByTagName("ScalarOperator")[0]?.getAttribute("ScalarString");
    const threads = own(operator, "RunTimeCountersPerThread");
    const ran = threads.reduce((sum, x) => sum + number(x, "ActualExecutions"), 0);
    const step: Step = {
      name: table ? `${physical} on ${bare(table)}` : physical,
      info: [index && bare(index), predicate && t("filter {0}", short(predicate))].filter(Boolean).join(" · "),
      depth,
      ms: 0,
      share: 0,
      note: measured && threads.length && !ran ? "This step never ran." : noteOf(physical, operator.getAttribute("LogicalOp") ?? ""),
      rows: measured ? undefined : t("about {0} rows", Math.round(number(operator, "EstimateRows"))),
      suggestion: null,
    };
    steps.push(step);
    tables.push(table);
    const below = elements(operator, "RelOp").filter((child) => {
      let up = child.parentElement;
      while (up && up.tagName !== "RelOp") up = up.parentElement;
      return up === operator;
    });
    const children = below.reduce((sum, child) => sum + walk(child, depth + 1), 0);
    const elapsed = Math.max(0, ...threads.map((x) => number(x, "ActualElapsedms")));
    // A batch mode operator counts its own time only; a row mode one, all under it too.
    const batch = threads.some((x) => x.getAttribute("ActualExecutionMode") === "Batch");
    const inclusive = batch ? elapsed + children : Math.max(elapsed, children);
    step.ms = inclusive - children;
    return inclusive;
  };

  const root = elements(document, "RelOp")[0];
  const inclusive = root ? walk(root, 0) : 0;
  if (!root) {
    const statement = elements(document, "StmtSimple")[0]?.getAttribute("StatementType") ?? "SELECT";
    steps.push({ name: statement, info: "", depth: 0, ms: 0, share: 0, note: "A step of the plan.", suggestion: null });
  }
  const totalMs = measured ? Math.max(inclusive, number(elements(document, "QueryTimeStats")[0], "ElapsedTime")) : 0;
  for (const step of steps) step.share = totalMs > 0 ? Math.min(100, Math.round((step.ms / totalMs) * 100)) : 0;
  const missing = missingIndex(document);
  if (missing) steps[Math.max(0, tables.indexOf(missing.table))].suggestion = missing.sql;
  return { totalMs, steps, estimated: sqlserver.estimated ?? undefined };
}
