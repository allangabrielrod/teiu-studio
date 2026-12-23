import { beforeEach, describe, expect, it, vi } from "vitest";

const connect = vi.fn();
vi.mock("../ipc", () => ({
  api: { connect, completion: vi.fn(async () => []) },
  toDbError: (e: unknown) => ({ kind: "connection", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { useApp } = await import("./store");

const table = { connectionId: "a", database: "other", schema: "public", name: "orders" };

describe("openTable", () => {
  beforeEach(() => {
    connect.mockReset();
    useApp.setState({
      activeId: "a",
      connected: { a: true },
      writable: { a: true },
      databases: {},
      runs: {},
      connecting: null,
      screen: { name: "workspace" },
    });
  });

  it("switches to the table's database, dropping write access, before showing it", async () => {
    // Act
    await useApp.getState().openTable(table);

    // Assert
    expect(useApp.getState()).toMatchObject({ databases: { a: "other" }, writable: {}, screen: { name: "table", table } });
  });

  it("does not show the table when its database cannot be opened", async () => {
    // Arrange
    connect.mockRejectedValue("denied");

    // Act
    await useApp.getState().openTable(table);

    // Assert
    expect(useApp.getState().screen).toEqual({ name: "workspace" });
  });
});
