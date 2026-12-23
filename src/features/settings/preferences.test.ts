import { beforeEach, describe, expect, it, vi } from "vitest";

const storage = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (key: string) => storage.get(key) ?? null,
  setItem: (key: string, value: string) => storage.set(key, value),
});

/** Imports the module anew, as when the app starts. */
async function start() {
  vi.resetModules();
  return import("./preferences");
}

describe("preferences", () => {
  beforeEach(() => storage.clear());

  it("start with the defaults", async () => {
    // Act
    const { usePreferences, defaults } = await start();

    // Assert
    expect(usePreferences.getState().values).toEqual(defaults);
  });

  it("keep up to 1,000 rows of a result by default", async () => {
    // Act
    const { defaults } = await start();

    // Assert
    expect(defaults.rowLimit).toBe(1000);
  });

  it("are read back after a restart", async () => {
    // Arrange
    (await start()).usePreferences.getState().set("tabWidth", 4);

    // Act
    const { usePreferences } = await start();

    // Assert
    expect(usePreferences.getState().values.tabWidth).toBe(4);
  });

  it("fall back to the defaults when the stored text is damaged", async () => {
    // Arrange
    storage.set("teiu-preferences", "{");

    // Act
    const { usePreferences, defaults } = await start();

    // Assert
    expect(usePreferences.getState().values).toEqual(defaults);
  });
});
