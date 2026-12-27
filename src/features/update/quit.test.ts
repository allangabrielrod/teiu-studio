// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const saveSession = vi.fn(async (_session: unknown) => {});
vi.mock("../../ipc", () => ({ api: { saveSession, clearSession: async () => {} }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { useApp } = await import("../../app/store");
const { dropTabs, keepTabs } = await import("./tabs");

describe("tabs typed in just before quitting", () => {
  beforeEach(() => {
    saveSession.mockClear();
    keepTabs();
    useApp.getState().setSql(1, `select ${Math.random()}`);
  });
  afterEach(() => dropTabs());

  it("are saved when a shortcut begins", async () => {
    // Act
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Meta" }));

    // Assert
    await vi.waitFor(() => expect(saveSession).toHaveBeenCalledTimes(1), { timeout: 200 });
  });

  it("are saved when something is clicked", async () => {
    // Act
    window.dispatchEvent(new Event("pointerdown"));

    // Assert
    await vi.waitFor(() => expect(saveSession).toHaveBeenCalledTimes(1), { timeout: 200 });
  });
});
