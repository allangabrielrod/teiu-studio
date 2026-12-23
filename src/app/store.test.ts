import { beforeEach, describe, expect, it, vi } from "vitest";

const connect = vi.fn();
const explainQuery = vi.fn();
vi.mock("../ipc", () => ({
  api: { connect, explainQuery, completion: vi.fn(async () => []) },
  toDbError: (e: unknown) => ({ kind: "connection", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { useApp } = await import("./store");

describe("useDatabase", () => {
  beforeEach(() => {
    connect.mockReset();
    useApp.setState({ activeId: "a", connected: { a: true }, writable: { a: true }, databases: {}, runs: {}, connecting: null });
  });

  it("opens a session on the picked database and drops write access", async () => {
    connect.mockResolvedValue(undefined);
    await useApp.getState().useDatabase("other");
    expect(connect).toHaveBeenCalledWith("a", "other");
    expect(useApp.getState()).toMatchObject({ databases: { a: "other" }, connected: { a: true }, writable: {} });
  });

  it("keeps the current database when the new one cannot be opened", async () => {
    connect.mockRejectedValue("denied");
    await useApp.getState().useDatabase("other");
    expect(useApp.getState()).toMatchObject({ databases: {}, connected: { a: true }, writable: { a: true }, connecting: null });
  });
});

describe("explain", () => {
  beforeEach(() => {
    explainQuery.mockReset();
    useApp.setState({ activeId: "a", connected: { a: true }, runs: {}, plans: {}, tabId: 1 });
  });

  it("waits for confirmation of a destructive statement", async () => {
    // Arrange
    explainQuery.mockResolvedValue({ status: "needsConfirmation", risks: [] });

    // Act
    await useApp.getState().explain("delete from t");

    // Assert
    expect(useApp.getState().plans[1].status).toBe("confirm");
  });

  it("does not mark the statement as confirmed on its own", async () => {
    // Arrange
    explainQuery.mockResolvedValue({ status: "done", plan: [] });

    // Act
    await useApp.getState().explain("delete from t");

    // Assert
    expect(explainQuery).toHaveBeenCalledWith("a", "delete from t", false);
  });

  it("does not start while another statement of the connection runs", async () => {
    // Arrange
    useApp.setState({ plans: { 2: { seq: 0, connectionId: "a", sql: "select 1", status: "running" } } });

    // Act
    await useApp.getState().explain("select 2");

    // Assert
    expect(explainQuery).not.toHaveBeenCalled();
  });
});
