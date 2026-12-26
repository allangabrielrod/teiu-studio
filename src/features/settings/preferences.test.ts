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

  it("are read back after a restart", async () => {
    // Arrange
    (await start()).usePreferences.getState().set("tabWidth", 4);

    // Act
    const { usePreferences } = await start();

    // Assert
    expect(usePreferences.getState().values.tabWidth).toBe(4);
  });

  it("keep the font size saved before the other font settings", async () => {
    // Arrange
    storage.set("teiu-preferences", JSON.stringify({ fontSize: 17, tabWidth: 4 }));

    // Act
    const { usePreferences } = await start();

    // Assert
    expect(usePreferences.getState().values.fontSize).toBe(17);
  });

  it("keep the tab width saved before as the indent width", async () => {
    // Arrange
    storage.set("teiu-preferences", JSON.stringify({ fontSize: 17, tabWidth: 4 }));

    // Act
    const { usePreferences } = await start();

    // Assert
    expect(usePreferences.getState().values.tabWidth).toBe(4);
  });

  it("replace a stored font size outside 10 to 24 with the default", async () => {
    // Arrange
    storage.set("teiu-preferences", JSON.stringify({ fontSize: 200 }));

    // Act
    const { usePreferences } = await start();

    // Assert
    expect(usePreferences.getState().values.fontSize).toBe(13);
  });

  it("put the font back to its defaults when asked to", async () => {
    // Arrange
    const { usePreferences } = await start();
    usePreferences.getState().set("fontWeight", 700);

    // Act
    usePreferences.getState().restoreFont();

    // Assert
    expect(usePreferences.getState().values.fontWeight).toBe(400);
  });

  it("keep the indentation when the font is restored", async () => {
    // Arrange
    const { usePreferences } = await start();
    usePreferences.getState().set("indentWith", "tabs");

    // Act
    usePreferences.getState().restoreFont();

    // Assert
    expect(usePreferences.getState().values.indentWith).toBe("tabs");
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

describe("update preferences", () => {
  beforeEach(() => storage.clear());

  it("checks for updates unless turned off", async () => {
    // Act
    const { usePreferences } = await start();

    // Assert
    expect(usePreferences.getState().values.autoUpdateCheck).toBe(true);
  });

  it("does not download in the background unless turned on", async () => {
    // Act
    const { usePreferences } = await start();

    // Assert
    expect(usePreferences.getState().values.autoUpdateDownload).toBe(false);
  });

  it("keeps the automatic check turned off", async () => {
    // Arrange
    (await start()).usePreferences.getState().set("autoUpdateCheck", false);

    // Act
    const { usePreferences } = await start();

    // Assert
    expect(usePreferences.getState().values.autoUpdateCheck).toBe(false);
  });
});
