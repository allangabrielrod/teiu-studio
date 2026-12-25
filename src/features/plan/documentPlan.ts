/** Turns MongoDB's `explain("executionStats")` of a find into the steps shown. */
import { translate } from "../../i18n";
import type { Plan, Step } from "./plan";

type Translate = (key: string, ...args: (string | number)[]) => string;

interface Stage {
  stage?: string;
  indexName?: string;
  filter?: unknown;
  sortPattern?: unknown;
  nReturned?: number;
  docsExamined?: number;
  keysExamined?: number;
  executionTimeMillisEstimate?: number;
  inputStage?: Stage;
  inputStages?: Stage[];
  thenStage?: Stage;
  elseStage?: Stage;
  outerStage?: Stage;
  innerStage?: Stage;
  executionStages?: Stage;
  shards?: (Stage & { shardName?: string })[];
  shardName?: string;
}

export interface Explained {
  executionStats?: {
    nReturned: number;
    executionTimeMillis: number;
    totalKeysExamined: number;
    totalDocsExamined: number;
    executionStages: Stage;
  };
}

export interface DocumentPlan extends Plan {
  returned: number;
  keys: number;
  documents: number;
}

const notes: Record<string, string> = {
  COLLSCAN: "Reads the whole collection.",
  IXSCAN: "Uses an index to find the documents.",
  FETCH: "Reads the documents the index points at.",
  SORT: "Sorts the documents in memory.",
  PROJECTION_SIMPLE: "Keeps only the fields asked for.",
  PROJECTION_DEFAULT: "Keeps only the fields asked for.",
  PROJECTION_COVERED: "Answers from the index, without reading the documents.",
  LIMIT: "Stops at the limit.",
  SKIP: "Passes over the first documents.",
  EXPRESS_IXSCAN: "Uses an index to find the documents.",
};

const children = (stage: Stage): Stage[] =>
  [stage.inputStage, ...(stage.inputStages ?? []), stage.thenStage, stage.elseStage, stage.outerStage, stage.innerStage, stage.executionStages, ...(stage.shards ?? [])].filter(
    (child): child is Stage => !!child,
  );

/** The fields a filter and a sort ask by, as the keys of an index to try. */
export function suggestKeys(filter: string, sort: string): string | null {
  try {
    const fields = (text: string): [string, unknown][] => (text.trim() ? Object.entries(JSON.parse(text)) : []);
    const keys: Record<string, number> = {};
    for (const [field] of fields(filter)) if (!field.startsWith("$") && field !== "_id") keys[field] = 1;
    for (const [field, order] of fields(sort)) if (typeof order === "number") keys[field] = order;
    return Object.keys(keys).length ? JSON.stringify(keys) : null;
  } catch {
    return null;
  }
}

export function parseDocumentPlan(explained: Explained, suggestion: string | null, t: Translate = (key, ...args) => translate("en-US", key, ...args)): DocumentPlan | null {
  const stats = explained.executionStats;
  if (!stats) return null;
  const total = stats.executionStages.executionTimeMillisEstimate ?? stats.executionTimeMillis;
  const steps: Step[] = [];
  const walk = (stage: Stage, depth: number) => {
    const below = children(stage);
    const named = stage.stage ?? stage.shardName;
    if (named) {
      const own = Math.max(0, (stage.executionTimeMillisEstimate ?? 0) - below.reduce((n, c) => n + (c.executionTimeMillisEstimate ?? 0), 0));
      const info = [
        stage.indexName,
        stage.sortPattern ? JSON.stringify(stage.sortPattern) : "",
        stage.filter ? JSON.stringify(stage.filter) : "",
        stage.nReturned === undefined ? "" : t("{0} returned", stage.nReturned),
      ];
      steps.push({
        name: named,
        info: info.filter(Boolean).join(" · "),
        depth,
        ms: own,
        share: total ? Math.round((own / total) * 100) : 0,
        note: notes[named] ?? "A step of the plan.",
        suggestion: named === "COLLSCAN" ? suggestion : null,
      });
    }
    for (const child of below) walk(child, named ? depth + 1 : depth);
  };
  walk(stats.executionStages, 0);
  if (!steps.length) return null;
  return { totalMs: stats.executionTimeMillis, steps, returned: stats.nReturned, keys: stats.totalKeysExamined, documents: stats.totalDocsExamined };
}
