import { describe, expect, it } from "vitest";
import { applyEvent, startRun } from "./run";
import { columnWidths } from "./widths";

describe("applyEvent", () => {
  const start = startRun(1, "c", "select 1", 0);

  it("accumulates rows and reports truncation", () => {
    let run = applyEvent(start, { type: "columns", names: ["n"] });
    run = applyEvent(run, { type: "rows", rows: [["1"]] });
    run = applyEvent(run, { type: "rows", rows: [["2"]] });
    run = applyEvent(run, { type: "statementEnd", affected: 5, truncated: true });
    expect(run).toMatchObject({ rows: [["1"], ["2"]], affected: 5, truncated: true });
  });

  it("shows only the last result set of a script", () => {
    let run = applyEvent(start, { type: "columns", names: ["a"] });
    run = applyEvent(run, { type: "rows", rows: [["1"]] });
    run = applyEvent(run, { type: "columns", names: ["b"] });
    expect(run).toMatchObject({ columns: ["b"], rows: [] });
  });
});

describe("columnWidths", () => {
  it("stays within bounds", () => {
    expect(columnWidths(["id", "note"], [["1", "x".repeat(500)]])).toEqual([70, 420]);
  });
});
