import { describe, expect, it } from "vitest";
import { parsePlan, suggestIndex, type PlanNode } from "./plan";

const node = (type: string, ms: number, extra: Partial<PlanNode> = {}): PlanNode => ({
  "Node Type": type,
  "Actual Total Time": ms,
  "Actual Loops": 1,
  ...extra,
});

const scan = (extra: Partial<PlanNode> = {}) =>
  node("Seq Scan", 5, {
    Schema: "public",
    "Relation Name": "orders",
    Filter: "(orders.status = 'paid'::text)",
    "Actual Rows": 10,
    "Rows Removed by Filter": 5000,
    ...extra,
  });

const explain = (plan: PlanNode) => [{ Plan: plan, "Execution Time": 10 }];

describe("parsePlan", () => {
  it("indents each step under its parent", () => {
    // Arrange
    const json = explain(node("Limit", 9, { Plans: [node("Sort", 8, { Plans: [scan()] })] }));

    // Act
    const { steps } = parsePlan(json);

    // Assert
    expect(steps.map((s) => s.depth)).toEqual([0, 1, 2]);
  });

  it("gives each step its time without the steps under it", () => {
    // Arrange
    const json = explain(node("Sort", 8, { Plans: [scan()] }));

    // Act
    const { steps } = parsePlan(json);

    // Assert
    expect(steps.map((s) => [s.ms, s.share])).toEqual([[3, 30], [5, 50]]);
  });

  it("adds up the loops of a repeated step", () => {
    // Arrange
    const json = explain(node("Index Scan", 0.5, { "Actual Loops": 4 }));

    // Act
    const { steps } = parsePlan(json);

    // Assert
    expect(steps[0].ms).toBe(2);
  });

  it("does not add up the time of parallel workers", () => {
    // Arrange
    const json = explain(node("Gather", 9, { "Workers Launched": 2, Plans: [scan({ "Actual Loops": 3 })] }));

    // Act
    const { steps } = parsePlan(json);

    // Assert
    expect(steps[1].ms).toBe(5);
  });
});

describe("suggestIndex", () => {
  it("suggests the filtered column of a scan that discards most rows", () => {
    // Act
    const suggestion = suggestIndex(scan());

    // Assert
    expect(suggestion).toBe('CREATE INDEX ON "public"."orders" (status);');
  });

  it("suggests every column of equalities joined by AND", () => {
    // Arrange
    const filtered = scan({ Filter: "(((orders.status)::text = 'paid'::text) AND (orders.customer_id = 3))" });

    // Act
    const suggestion = suggestIndex(filtered);

    // Assert
    expect(suggestion).toBe('CREATE INDEX ON "public"."orders" (status, customer_id);');
  });

  it.each([
    ["the filter has OR", { Filter: "((orders.status = 'paid'::text) OR (orders.id = 1))" }],
    ["the filter calls a function", { Filter: "(lower(orders.status) = 'paid'::text)" }],
    ["the filter compares two columns", { Filter: "(orders.total > orders.paid)" }],
    ["the scan keeps a large part of the table", { "Actual Rows": 2000 }],
    ["the table is small", { "Rows Removed by Filter": 20 }],
    ["the table is temporary", { Schema: "pg_temp_3" }],
    ["the step already uses an index", { "Node Type": "Index Scan" }],
  ] as [string, Partial<PlanNode>][])("suggests nothing when %s", (_, change) => {
    // Act
    const suggestion = suggestIndex(scan(change));

    // Assert
    expect(suggestion).toBeNull();
  });
});
