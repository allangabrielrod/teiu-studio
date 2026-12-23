import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  connect: vi.fn(),
  setWritable: vi.fn(),
  deleteConnection: vi.fn(async () => {}),
  listConnections: vi.fn(async () => []),
  completion: vi.fn(async () => []),
}));
vi.mock("../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "connection", message: String(e) }) }));
const storage = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (key: string) => storage.get(key) ?? null,
  setItem: (key: string, value: string) => void storage.set(key, value),
});

/** Imports the store anew, as a restart of the app would. */
async function restart() {
  vi.resetModules();
  return (await import("./store")).useApp;
}

describe("the last picked database", () => {
  beforeEach(() => {
    storage.clear();
    storage.set("teiu-databases", JSON.stringify({ a: "other" }));
    api.connect.mockReset().mockResolvedValue(undefined);
    api.setWritable.mockReset();
  });

  it("is opened after a restart", async () => {
    // Arrange
    const useApp = await restart();

    // Act
    await useApp.getState().open("a");

    // Assert
    expect(api.connect).toHaveBeenCalledWith("a", "other");
  });

  it("is stored when picked", async () => {
    // Arrange
    const useApp = await restart();
    useApp.setState({ activeId: "a", connected: { a: true } });

    // Act
    await useApp.getState().useDatabase("third");

    // Assert
    expect(JSON.parse(storage.get("teiu-databases")!)).toEqual({ a: "third" });
  });

  it("does not grant write access when restored", async () => {
    // Arrange
    const useApp = await restart();

    // Act
    await useApp.getState().open("a");

    // Assert
    expect(api.setWritable).not.toHaveBeenCalled();
  });

  it("gives way to the default one when it cannot be opened", async () => {
    // Arrange
    api.connect.mockRejectedValueOnce("gone");
    const useApp = await restart();

    // Act
    await useApp.getState().open("a");

    // Assert
    expect(api.connect).toHaveBeenLastCalledWith("a", null);
  });

  it("is forgotten when only the default one opens", async () => {
    // Arrange
    api.connect.mockRejectedValueOnce("gone");
    const useApp = await restart();

    // Act
    await useApp.getState().open("a");

    // Assert
    expect(JSON.parse(storage.get("teiu-databases")!)).toEqual({});
  });

  it("is kept when the server cannot be reached", async () => {
    // Arrange
    api.connect.mockRejectedValue("down");
    const useApp = await restart();

    // Act
    await useApp.getState().open("a");

    // Assert
    expect(JSON.parse(storage.get("teiu-databases")!)).toEqual({ a: "other" });
  });

  it("is forgotten with its deleted connection", async () => {
    // Arrange
    const useApp = await restart();

    // Act
    await useApp.getState().remove("a");

    // Assert
    expect(JSON.parse(storage.get("teiu-databases")!)).toEqual({});
  });
});

it("forgets the open nodes of a deleted connection", async () => {
  // Arrange
  storage.clear();
  storage.set("teiu-tree", JSON.stringify({ a: { node: true } }));
  const useApp = await restart();

  // Act
  await useApp.getState().remove("a");

  // Assert
  expect(JSON.parse(storage.get("teiu-tree")!)).toEqual({});
});
