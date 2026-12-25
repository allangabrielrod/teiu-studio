import { describe, expect, it } from "vitest";
import { applyEvent, startRun } from "./run";
import { columnWidths } from "./widths";

describe("applyEvent", () => {
  const start = startRun(1, "c", "select 1", 0);

  const truncatedRun = () => {
    let run = applyEvent(start, { type: "columns", names: ["n"] });
    run = applyEvent(run, { type: "rows", rows: [["1"]] });
    return applyEvent(run, { type: "rows", rows: [["2"]] });
  };
  const end = { type: "statementEnd", affected: 5, truncated: true, clipped: false } as const;

  it("accumulates the rows of a result", () => {
    // Act
    const run = truncatedRun();

    // Assert
    expect(run.rows).toEqual([["1"], ["2"]]);
  });

  it("reports that a result was truncated", () => {
    // Arrange
    const received = truncatedRun();

    // Act
    const run = applyEvent(received, end);

    // Assert
    expect(run).toMatchObject({ affected: 5, truncated: true });
  });

  it("shows only the last result set of a script", () => {
    // Arrange
    const first = applyEvent(applyEvent(start, { type: "columns", names: ["a"] }), { type: "rows", rows: [["1"]] });

    // Act
    const run = applyEvent(first, { type: "columns", names: ["b"] });

    // Assert
    expect(run).toMatchObject({ columns: ["b"], rows: [] });
  });
});

describe("applyEvent with binary columns", () => {
  it("remembers which columns of the result are binary", () => {
    // Arrange
    const start = applyEvent(startRun(1, "c", "select 1", 0), { type: "columns", names: ["a", "b"] });

    // Act
    const run = applyEvent(start, { type: "binaryColumns", columns: [1] });

    // Assert
    expect(run.binary).toEqual([1]);
  });

  it("forgets them for the next result of the script", () => {
    // Arrange
    const first = applyEvent(startRun(1, "c", "select 1", 0), { type: "binaryColumns", columns: [0] });

    // Act
    const run = applyEvent(first, { type: "columns", names: ["a"] });

    // Assert
    expect(run.binary).toEqual([]);
  });
});

describe("applyEvent with column types", () => {
  it("remembers the type of each column of the result", () => {
    // Arrange
    const start = applyEvent(startRun(1, "c", "select 1", 0), { type: "columns", names: ["a"] });

    // Act
    const run = applyEvent(start, { type: "columnTypes", types: ["DATE"] });

    // Assert
    expect(run.types).toEqual(["DATE"]);
  });
});

describe("applyEvent with a cut value", () => {
  it("remembers that the result holds a cut value", () => {
    // Arrange
    const start = startRun(1, "c", "select 1", 0);

    // Act
    const run = applyEvent(start, { type: "statementEnd", affected: 1, truncated: false, clipped: true });

    // Assert
    expect(run.clipped).toBe(true);
  });
});

describe("columnWidths", () => {
  it("stays within bounds", () => {
    // Act
    const widths = columnWidths(["id", "note"], [["1", "x".repeat(500)]]);

    // Assert
    expect(widths).toEqual([70, 420]);
  });
});
