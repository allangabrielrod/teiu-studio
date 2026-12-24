import { beforeEach, describe, expect, it, vi } from "vitest";

let art: typeof import(".");

describe("theme art", () => {
  beforeEach(async () => {
    vi.resetModules();
    art = await import(".");
  });

  it("loads the mascot of the theme", async () => {
    // Act
    await art.loadArt("amber");

    // Assert
    expect(art.mascot("amber")).toContain("<svg");
  });

  it("loads the walking mascot of the theme", async () => {
    // Act
    await art.loadArt("amber");

    // Assert
    expect(art.walker("amber")).toContain("<svg");
  });

  it("leaves the other themes unloaded", async () => {
    // Act
    await art.loadArt("amber");

    // Assert
    expect(art.mascot("cyan")).toBe("");
  });

  it("uses the teiu art for a theme without its own", async () => {
    // Act
    await art.loadArt("gone");

    // Assert
    expect(art.mascot("gone")).toContain("<svg");
  });

  it("loads the mascot of every theme for the previews", async () => {
    // Act
    await art.loadMascots();

    // Assert
    expect(art.themes.filter(({ id }) => !art.mascot(id))).toEqual([]);
  });
});
