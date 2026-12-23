import { beforeEach, describe, expect, it, vi } from "vitest";

const storage = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (key: string) => storage.get(key) ?? null,
  setItem: (key: string, value: string) => void storage.set(key, value),
});

/** Imports the module anew, as a restart of the app would. */
async function restart() {
  vi.resetModules();
  return import("./memory");
}

describe("tree memory", () => {
  beforeEach(() => storage.clear());

  it("restores an open node after a restart", async () => {
    // Arrange
    (await restart()).useTreeMemory.getState().setOpen("a", "node", true);

    // Act
    const { useTreeMemory } = await restart();

    // Assert
    expect(useTreeMemory.getState().open.a).toEqual({ node: true });
  });

  it("forgets the nodes of a connection", async () => {
    // Arrange
    const { useTreeMemory } = await restart();
    useTreeMemory.getState().setOpen("a", "node", true);

    // Act
    useTreeMemory.getState().forget("a");

    // Assert
    expect(JSON.parse(storage.get("teiu-tree")!)).toEqual({});
  });

  it("starts empty when what was stored cannot be read", async () => {
    // Arrange
    storage.set("teiu-tree", "{");

    // Act
    const { useTreeMemory } = await restart();

    // Assert
    expect(useTreeMemory.getState().open).toEqual({});
  });
});
