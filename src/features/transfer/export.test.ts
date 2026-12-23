import { beforeEach, describe, expect, it, vi } from "vitest";
import { startRun } from "../results/run";

const exportData = vi.fn();
vi.mock("../../ipc", () => ({
  api: { exportData, cancelExport: vi.fn() },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { useApp } = await import("../../app/store");
const { canExport, resultWarnings, useExport } = await import("./export");

const done = { ...startRun(1, "c", "select 1", 0), status: "done" as const, columns: ["n"], rows: [["1"]] };
const source = { kind: "table" as const, schema: "public", table: "orders" };
const options = { format: "csv" as const, columnNames: true, guardFormulas: true };

describe("canExport", () => {
  it("allows a finished result with columns", () => {
    // Act
    const allowed = canExport(done);

    // Assert
    expect(allowed).toBe(true);
  });

  it("refuses a result that is still running", () => {
    // Act
    const allowed = canExport({ ...done, status: "running" });

    // Assert
    expect(allowed).toBe(false);
  });

  it("refuses a statement that returned no columns", () => {
    // Act
    const allowed = canExport({ ...done, columns: null });

    // Assert
    expect(allowed).toBe(false);
  });
});

describe("resultWarnings", () => {
  it("says nothing about a whole result", () => {
    // Act
    const warnings = resultWarnings(done);

    // Assert
    expect(warnings).toEqual([]);
  });

  it("says how many rows a truncated result holds", () => {
    // Act
    const warnings = resultWarnings({ ...done, truncated: true });

    // Assert
    expect(warnings).toEqual([[expect.stringContaining("The query is not run again"), 1]]);
  });

  it("says that values were cut", () => {
    // Act
    const warnings = resultWarnings({ ...done, clipped: true });

    // Assert
    expect(warnings).toEqual([[expect.stringContaining("were cut")]]);
  });
});

describe("useExport", () => {
  beforeEach(() => {
    exportData.mockReset();
    useApp.setState({ toast: "", language: "en-US" });
    useExport.setState({ phase: "idle", startedAt: 0 });
  });

  it("shows progress only once the save dialog has closed", async () => {
    // Arrange
    const phases: string[] = [];
    exportData.mockImplementation(async (_id, _source, _options, onStart) => {
      phases.push(useExport.getState().phase);
      onStart();
      phases.push(useExport.getState().phase);
      return null;
    });

    // Act
    await useExport.getState().start("c", source, options);

    // Assert
    expect(phases).toEqual(["choosing", "writing"]);
  });

  it("reports the rows and the file written", async () => {
    // Arrange
    exportData.mockResolvedValue({ path: "/tmp/orders.csv", rows: 3 });

    // Act
    await useExport.getState().start("c", source, options);

    // Assert
    expect(useApp.getState().toast).toBe("Exported 3 rows to /tmp/orders.csv");
  });

  it("stays quiet when the save dialog is dismissed", async () => {
    // Arrange
    exportData.mockResolvedValue(null);

    // Act
    await useExport.getState().start("c", source, options);

    // Assert
    expect(useApp.getState().toast).toBe("");
  });

  it("reports a failed export", async () => {
    // Arrange
    exportData.mockRejectedValue("disk full");

    // Act
    await useExport.getState().start("c", source, options);

    // Assert
    expect(useApp.getState().toast).toBe("disk full");
  });

  it("becomes idle after a failed export", async () => {
    // Arrange
    exportData.mockRejectedValue("disk full");

    // Act
    await useExport.getState().start("c", source, options);

    // Assert
    expect(useExport.getState().phase).toBe("idle");
  });

  it("does not start a second export while one is running", async () => {
    // Arrange
    useExport.setState({ phase: "writing" });

    // Act
    await useExport.getState().start("c", source, options);

    // Assert
    expect(exportData).not.toHaveBeenCalled();
  });
});
