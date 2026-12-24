import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../ipc", () => ({ api: {}, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { useApp } = await import("./store");
const { useTables, emptyTable } = await import("../features/table/store");
const { usePreferences, defaults } = await import("../features/settings/preferences");
const { useBackup } = await import("../features/backup/backup");
const { checkIdle, touch } = await import("./idle");

const MINUTE = 60_000;
const disconnectIdle = vi.fn(async () => {});

describe("idle disconnect", () => {
  beforeEach(() => {
    disconnectIdle.mockClear();
    useApp.setState({ connected: { a: true }, activeId: "a", runs: {}, plans: {}, disconnectIdle });
    useTables.setState({ tables: {} });
    usePreferences.setState({ values: defaults });
    useBackup.setState({ runningOn: null });
    touch("a", 0);
  });

  it("closes a connection unused for the whole period", () => {
    // Act
    checkIdle(30 * MINUTE);

    // Assert
    expect(disconnectIdle).toHaveBeenCalledWith("a");
  });

  it("keeps a connection used within the period", () => {
    // Arrange
    touch("a", 10 * MINUTE);

    // Act
    checkIdle(30 * MINUTE);

    // Assert
    expect(disconnectIdle).not.toHaveBeenCalled();
  });

  it("never closes when set to never", () => {
    // Arrange
    usePreferences.setState({ values: { ...defaults, idleDisconnect: null } });

    // Act
    checkIdle(600 * MINUTE);

    // Assert
    expect(disconnectIdle).not.toHaveBeenCalled();
  });

  it("keeps a connection with a running query", () => {
    // Arrange
    useApp.setState({ runs: { 1: { connectionId: "a", status: "running" } as never } });

    // Act
    checkIdle(30 * MINUTE);

    // Assert
    expect(disconnectIdle).not.toHaveBeenCalled();
  });

  it("keeps a connection with a statement waiting for confirmation", () => {
    // Arrange
    useApp.setState({ plans: { 1: { connectionId: "a", status: "confirm" } as never } });

    // Act
    checkIdle(30 * MINUTE);

    // Assert
    expect(disconnectIdle).not.toHaveBeenCalled();
  });

  it("keeps a connection with unsaved table edits", () => {
    // Arrange
    const key = JSON.stringify(["a", "db", "public", "t"]);
    useTables.setState({ tables: { [key]: { ...emptyTable, added: [{ id: 1, values: {} }] } } });

    // Act
    checkIdle(30 * MINUTE);

    // Assert
    expect(disconnectIdle).not.toHaveBeenCalled();
  });

  it("starts the period when an operation ends, not when it began", () => {
    // Arrange
    useApp.setState({ runs: { 1: { connectionId: "a", status: "running" } as never } });
    checkIdle(40 * MINUTE);
    useApp.setState({ runs: {} });

    // Act
    checkIdle(41 * MINUTE);

    // Assert
    expect(disconnectIdle).not.toHaveBeenCalled();
  });

  it("keeps a connection while its backup or restore runs", () => {
    // Arrange
    useBackup.setState({ runningOn: "a" });

    // Act
    checkIdle(30 * MINUTE);

    // Assert
    expect(disconnectIdle).not.toHaveBeenCalled();
  });

  it("waits a whole period before asking again", () => {
    // Arrange
    checkIdle(30 * MINUTE);

    // Act
    checkIdle(31 * MINUTE);

    // Assert
    expect(disconnectIdle).toHaveBeenCalledTimes(1);
  });
});
