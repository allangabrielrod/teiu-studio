import { describe, expect, it } from "vitest";
import { parseDocumentPlan, suggestKeys } from "./documentPlan";

const explained = {
  executionStats: {
    nReturned: 2, executionTimeMillis: 10, totalKeysExamined: 0, totalDocsExamined: 50,
    executionStages: { stage: "SORT", executionTimeMillisEstimate: 10, inputStage: { stage: "COLLSCAN", executionTimeMillisEstimate: 8 } },
  },
};

describe("MongoDB plan", () => {
  it("lists each stage under the one it feeds", () => {
    // Act
    const plan = parseDocumentPlan(explained, null)!;

    // Assert
    expect(plan.steps.map((s) => [s.name, s.depth])).toEqual([["SORT", 0], ["COLLSCAN", 1]]);
  });

  it("gives a stage the time not spent under it", () => {
    // Act
    const plan = parseDocumentPlan(explained, null)!;

    // Assert
    expect(plan.steps.map((s) => s.share)).toEqual([20, 80]);
  });

  it("suggests an index on a scan of the whole collection", () => {
    // Act
    const plan = parseDocumentPlan(explained, '{"stock":1}')!;

    // Assert
    expect(plan.steps.map((s) => s.suggestion)).toEqual([null, '{"stock":1}']);
  });

  it("suggests keys from the fields filtered and sorted by", () => {
    // Act
    const keys = suggestKeys('{"stock": {"$gt": 0}, "$or": []}', '{"name": -1}');

    // Assert
    expect(keys).toBe('{"stock":1,"name":-1}');
  });
});
