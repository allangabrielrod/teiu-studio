import { beforeEach, describe, expect, it, vi } from "vitest";

const connect = vi.fn();
vi.mock("../ipc", () => ({
  api: { connect, completion: vi.fn(async () => []) },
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
