import { beforeEach, describe, expect, it, vi } from "vitest";

const setAppIcon = vi.fn();
vi.mock("../ipc", () => ({ api: { setAppIcon } }));
vi.stubGlobal("navigator", { userAgent: "Linux" });

const { appIcon, showThemeIcon } = await import("./appIcon");
const { themes } = await import(".");

const png = new Uint8Array([1]);

describe("appIcon", () => {
  it("has a variant of its own for every theme on every platform", () => {
    // Act
    const icons = themes.flatMap(({ id }) => [appIcon(id, false), appIcon(id, true)]);

    // Assert
    expect(new Set(icons).size).toBe(themes.length * 2);
  });

  it("falls back to the teiu icon for an unknown theme", () => {
    // Act
    const icon = appIcon("gone", false);

    // Assert
    expect(icon).toBe(appIcon("teiu", false));
  });
});

describe("showThemeIcon", () => {
  beforeEach(() => {
    setAppIcon.mockReset().mockResolvedValue(undefined);
  });

  it("draws the full-tile icon of the theme outside macOS", async () => {
    // Arrange
    const draw = vi.fn().mockResolvedValue(png);

    // Act
    await showThemeIcon("amber", draw);

    // Assert
    expect(draw).toHaveBeenCalledWith(appIcon("amber", false));
  });

  it("sends the drawn image to the app", async () => {
    // Act
    await showThemeIcon("amber", async () => png);

    // Assert
    expect(setAppIcon).toHaveBeenCalledWith(png);
  });

  it("drops an older theme that finishes drawing after a newer one", async () => {
    // Arrange
    let finishOlder!: (value: Uint8Array) => void;
    const older = showThemeIcon("amber", () => new Promise((done) => (finishOlder = done)));
    await showThemeIcon("cyan", async () => png);

    // Act
    finishOlder(new Uint8Array([2]));
    await older;

    // Assert
    expect(setAppIcon.mock.calls).toEqual([[png]]);
  });

  it("leaves the icon alone when it cannot be drawn", async () => {
    // Act
    await showThemeIcon("amber", () => Promise.reject(new Error("no canvas")));

    // Assert
    expect(setAppIcon).not.toHaveBeenCalled();
  });

  it("does not fail when the system refuses the icon", async () => {
    // Arrange
    setAppIcon.mockRejectedValue("refused");

    // Act
    const shown = showThemeIcon("amber", async () => png);

    // Assert
    await expect(shown).resolves.toBeUndefined();
  });
});
