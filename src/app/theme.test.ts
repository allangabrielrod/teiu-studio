import { beforeEach, describe, expect, it, vi } from "vitest";

const loadArt = vi.fn<(theme: string) => Promise<void>>();
vi.mock("../theme", () => ({ loadArt }));
vi.mock("../ipc", () => ({ api: {}, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("navigator", { userAgent: "Linux" });

const { useApp } = await import("./store");

/** Holds each theme's art until the test releases it. */
const holdArt = () => {
  const release: Record<string, () => void> = {};
  loadArt.mockImplementation((theme) => new Promise((done) => (release[theme] = done)));
  return release;
};

describe("setTheme", () => {
  beforeEach(() => {
    loadArt.mockReset().mockResolvedValue(undefined);
    useApp.setState({ theme: "teiu" });
  });

  it("keeps the current theme while the art of the new one loads", () => {
    // Arrange
    holdArt();

    // Act
    useApp.getState().setTheme("amber");

    // Assert
    expect(useApp.getState().theme).toBe("teiu");
  });

  it("shows the new theme once its art is loaded", async () => {
    // Act
    useApp.getState().setTheme("amber");

    // Assert
    await vi.waitFor(() => expect(useApp.getState().theme).toBe("amber"));
  });

  it("keeps the last picked theme when an older one finishes loading later", async () => {
    // Arrange
    const release = holdArt();
    useApp.getState().setTheme("amber");
    useApp.getState().setTheme("cyan");
    release.cyan();

    // Act
    release.amber();
    await new Promise<void>((done) => queueMicrotask(done));

    // Assert
    expect(useApp.getState().theme).toBe("cyan");
  });
});
