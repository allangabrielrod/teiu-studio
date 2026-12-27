import { beforeEach, describe, expect, it, vi } from "vitest";

const takeSession = vi.fn();
vi.mock("../../ipc", () => ({
  api: { takeSession, listConnections: vi.fn(async () => []) },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { useApp } = await import("../../app/store");

const kept = { tabs: [{ id: 3, label: "query_3.sql", sql: "select 3" }], tabId: 3 };
const initial = useApp.getState();

beforeEach(() => {
  useApp.setState(initial, true);
  takeSession.mockResolvedValue(kept);
});

describe("after an update", () => {
  it("brings back the tabs with their text", async () => {
    // Act
    await useApp.getState().load();

    // Assert
    expect(useApp.getState().tabs).toEqual(kept.tabs);
  });

  it("numbers new tabs after the ones that came back", async () => {
    // Arrange
    await useApp.getState().load();

    // Act
    useApp.getState().newTab();

    // Assert
    expect(useApp.getState().tabId).toBeGreaterThan(3);
  });

  it("does not replace the tabs again when the connections are read later", async () => {
    // Arrange
    await useApp.getState().load();
    useApp.getState().setSql(3, "select 'newer'");

    // Act
    await useApp.getState().load();

    // Assert
    expect(useApp.getState().tabs[0].sql).toBe("select 'newer'");
  });

  it("starts with the empty tab when nothing was kept", async () => {
    // Arrange
    takeSession.mockResolvedValue(null);

    // Act
    await useApp.getState().load();

    // Assert
    expect(useApp.getState().tabs).toEqual(initial.tabs);
  });
});
