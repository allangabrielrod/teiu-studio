import { beforeEach, describe, expect, it, vi } from "vitest";

const api = {
  connect: vi.fn(async () => {}),
  completion: vi.fn(async () => []),
  deleteConnection: vi.fn(async () => {}),
  listConnections: vi.fn(async () => []),
  runQuery: vi.fn(async () => ({ status: "done" })),
};
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "other", message: String(e) }) }));
const storage = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (key: string) => storage.get(key) ?? null,
  setItem: (key: string, value: string) => void storage.set(key, value),
});

const { useApp } = await import("../../app/store");
const { readLastUsed } = await import("./lastUsed");

describe("time of last use", () => {
  beforeEach(() => {
    vi.useFakeTimers({ now: 1000 });
    storage.clear();
    api.connect.mockReset().mockResolvedValue(undefined);
    useApp.setState({ connections: [], connected: {}, databases: {}, activeId: null, runs: {} });
  });

  it("is recorded when a connection opens", async () => {
    // Act
    await useApp.getState().open("a");

    // Assert
    expect(readLastUsed()).toEqual({ a: 1000 });
  });

  it("is not recorded when the connection fails", async () => {
    // Arrange
    api.connect.mockRejectedValue("refused");

    // Act
    await useApp.getState().open("a");

    // Assert
    expect(readLastUsed()).toEqual({});
  });

  it("is updated when a query runs", async () => {
    // Arrange
    await useApp.getState().open("a");
    vi.setSystemTime(2000);

    // Act
    await useApp.getState().run("SELECT 1");

    // Assert
    expect(readLastUsed()).toEqual({ a: 2000 });
  });

  it("is forgotten when the connection is deleted", async () => {
    // Arrange
    await useApp.getState().open("a");

    // Act
    await useApp.getState().remove("a");

    // Assert
    expect(readLastUsed()).toEqual({});
  });
});
