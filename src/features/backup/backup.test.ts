import { beforeEach, describe, expect, it, vi } from "vitest";

const backUp = vi.fn();
const restoreBackup = vi.fn();
const listBackups = vi.fn();
const completion = vi.fn(async () => []);
vi.mock("../../ipc", () => ({
  api: { backUp, restoreBackup, listBackups, completion },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { fileSize, newDatabaseName, useBackup } = await import("./backup");
const { useApp } = await import("../../app/store");

const request = { database: "shop", contents: "full" as const, compress: true, encryption: null };
const picked = { connectionId: "c", source: { kind: "backup" as const, id: "b" }, label: "today", database: "shop", encrypted: false };
const problem = { kind: "other", message: "pg_dump could not back up the database", detail: null, hint: null, line: null };

beforeEach(() => {
  backUp.mockReset().mockResolvedValue({});
  restoreBackup.mockReset().mockResolvedValue(undefined);
  listBackups.mockReset().mockResolvedValue({ folder: "/b", backups: [], schedules: [] });
  useBackup.setState({ backups: [], running: null, picked: null, failure: null, restored: null });
  useApp.setState({ toast: "", treeVersion: {} });
});

describe("newDatabaseName", () => {
  it("appends _restored to the database", () => {
    // Act
    const name = newDatabaseName("shop", ["shop"]);

    // Assert
    expect(name).toBe("shop_restored");
  });

  it("numbers the name when the database exists", () => {
    // Act
    const name = newDatabaseName("shop", ["shop_restored", "shop_restored_2"]);

    // Assert
    expect(name).toBe("shop_restored_3");
  });
});

describe("fileSize", () => {
  it("uses the largest unit that keeps the number whole", () => {
    // Act
    const size = fileSize(48 * 1024 * 1024);

    // Assert
    expect(size).toBe("48 MB");
  });
});

describe("useBackup", () => {
  it("reads the list again after a backup fails", async () => {
    // Arrange
    backUp.mockRejectedValue(problem);

    // Act
    await useBackup.getState().backUp("c", request);

    // Assert
    expect(listBackups).toHaveBeenCalled();
  });

  it("keeps why a backup failed", async () => {
    // Arrange
    backUp.mockRejectedValue(problem);

    // Act
    await useBackup.getState().backUp("c", request);

    // Assert
    expect(useBackup.getState().failure).toEqual({ connectionId: "c", error: problem });
  });

  it("does not report a cancelled backup as a failure", async () => {
    // Arrange
    backUp.mockRejectedValue({ ...problem, kind: "cancelled", message: "Backup cancelled" });

    // Act
    await useBackup.getState().backUp("c", request);

    // Assert
    expect(useBackup.getState().failure).toBeNull();
  });

  it("does not start a restore while a backup runs", async () => {
    // Arrange
    useBackup.setState({ running: "backup", picked });

    // Act
    await useBackup.getState().restore({ kind: "new", database: "shop_restored" }, null);

    // Assert
    expect(restoreBackup).not.toHaveBeenCalled();
  });

  it("refreshes the tree after a restore", async () => {
    // Arrange
    useBackup.setState({ picked });

    // Act
    await useBackup.getState().restore({ kind: "new", database: "shop_restored" }, null);

    // Assert
    expect(useApp.getState().treeVersion.c).toBe(1);
  });
});
