import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PickedFile } from "../../ipc";

const importFile = vi.fn();
const chooseImportFile = vi.fn();
const completion = vi.fn(async () => []);
vi.mock("../../ipc", () => ({
  api: { importFile, chooseImportFile, completion, cancelImport: vi.fn() },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { useApp } = await import("../../app/store");
const { useImport } = await import("./import");

const file: PickedFile = { token: "t1", name: "orders.csv", format: "csv" };
const target = { schema: "public", table: "orders" };
const risky = { status: "needsConfirmation", risks: [{ kind: "drop", object: "x", rows: null }], more: 0, sql: "DROP TABLE x;" };

describe("useImport", () => {
  beforeEach(() => {
    importFile.mockReset().mockResolvedValue({ status: "done", rows: 3, statements: 1 });
    chooseImportFile.mockReset();
    useApp.setState({ treeVersion: {} });
    useImport.setState({ file, running: false, pending: null, result: null });
  });

  it("keeps the picked file when the dialog is dismissed", async () => {
    // Arrange
    chooseImportFile.mockResolvedValue(null);

    // Act
    await useImport.getState().choose();

    // Assert
    expect(useImport.getState().file).toEqual(file);
  });

  it("lets the file go when part of it stayed, so it is not imported twice", async () => {
    // Arrange
    importFile.mockRejectedValue({ kind: "sql", message: "x", detail: null, hint: null, line: null, partial: true });

    // Act
    await useImport.getState().start("c", target);

    // Assert
    expect(useImport.getState().file).toBeNull();
  });

  it("reports the rows imported", async () => {
    // Act
    await useImport.getState().start("c", target);

    // Assert
    expect(useImport.getState().result).toEqual({ file: "orders.csv", format: "csv", rows: 3, statements: 1 });
  });

  it("lets the file go after importing it", async () => {
    // Act
    await useImport.getState().start("c", target);

    // Assert
    expect(useImport.getState().file).toBeNull();
  });

  it("makes the tree load again after an import", async () => {
    // Act
    await useImport.getState().start("c", target);

    // Assert
    expect(useApp.getState().treeVersion.c).toBe(1);
  });

  it("keeps the file to try again when the import fails", async () => {
    // Arrange
    importFile.mockRejectedValue({ kind: "sql", message: "bad value" });

    // Act
    await useImport.getState().start("c", target);

    // Assert
    expect(useImport.getState().file).toEqual(file);
  });

  it("starts unconfirmed", async () => {
    // Act
    await useImport.getState().start("c", target);

    // Assert
    expect(importFile).toHaveBeenCalledWith("c", "t1", target, false);
  });

  it("waits for confirmation of a destructive script", async () => {
    // Arrange
    importFile.mockResolvedValue(risky);

    // Act
    await useImport.getState().start("c", null);

    // Assert
    expect(useImport.getState().pending).toMatchObject({ connectionId: "c", sql: "DROP TABLE x;" });
  });

  it("forgets a declined confirmation when another file is picked", async () => {
    // Arrange
    importFile.mockResolvedValue(risky);
    await useImport.getState().start("c", null);

    // Act
    useImport.getState().pick({ ...file, token: "t2" });

    // Assert
    expect(useImport.getState().pending).toBeNull();
  });

  it("keeps the file being imported when another is dropped", () => {
    // Arrange
    useImport.setState({ running: true });

    // Act
    useImport.getState().pick({ ...file, token: "t2" });

    // Assert
    expect(useImport.getState().file).toEqual(file);
  });

  it("does not start a second import while one is running", async () => {
    // Arrange
    useImport.setState({ running: true });

    // Act
    await useImport.getState().start("c", target);

    // Assert
    expect(importFile).not.toHaveBeenCalled();
  });
});
