// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backup, Library, Profile } from "../../ipc";

const connect = vi.fn(async (_id: string, _database: string | null) => {});
const completion = vi.fn(async () => []);
const listSaved = vi.fn<() => Promise<Library>>();
const listBackups = vi.fn<() => Promise<{ folder: string; backups: Backup[] }>>();
const profileSnapshot = vi.fn();
vi.mock("../../ipc", () => ({
  api: { connect, completion, listSaved, listBackups, profileSnapshot },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
const storage = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (key: string) => storage.get(key) ?? null,
  setItem: (key: string, value: string) => void storage.set(key, value),
});
vi.stubGlobal("navigator", { userAgent: "Mac" });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useBackup } = await import("../backup/backup");
const { useProfiler } = await import("../profiler/store");
const { HomeScreen } = await import("./HomeScreen");

const shop: Profile = {
  id: "a", name: "shop_dev", host: "localhost", port: 5432, database: "shop", user: "u", ssl: "off", environment: "development", readOnly: false,
};
const old: Backup = {
  id: "1", connectionId: "a", database: "shop", contents: "full", createdAt: 0, path: "/b.dump", size: 10, encrypted: false, check: "notVerified", scheduled: false,
};

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<HomeScreen />));
const button = (text: string) => [...host.querySelectorAll("button")].find((b) => b.textContent!.includes(text))!;
const click = (element: Element) => act(async () => (element as HTMLElement).click());
const section = (label: string) => host.querySelector(`section[aria-label="${label}"]`);

describe("HomeScreen", () => {
  beforeEach(() => {
    storage.clear();
    connect.mockClear();
    listSaved.mockReset().mockResolvedValue({ queries: [], folders: [] });
    listBackups.mockReset().mockResolvedValue({ folder: "/backups", backups: [] });
    useApp.setState({ connections: [shop], connected: {}, databases: {}, activeId: null, screen: { name: "home" }, searching: false });
    useBackup.setState({ backups: [] });
    useProfiler.setState({ target: "", snapshot: null });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("does not connect to any database by itself", async () => {
    // Act
    await render();

    // Assert
    expect(connect).not.toHaveBeenCalled();
  });

  it("connects to a recent connection that is clicked", async () => {
    // Arrange
    await render();

    // Act
    await click(button("shop_dev"));

    // Assert
    expect(connect).toHaveBeenCalledWith("a", null);
  });

  it("shows when a connection was last used", async () => {
    // Arrange
    storage.set("teiu-last-used", JSON.stringify({ a: new Date().setHours(12, 0, 0, 0) }));

    // Act
    await render();

    // Assert
    expect(button("shop_dev").textContent).toContain("12:00");
  });

  it("opens the command search", async () => {
    // Arrange
    await render();

    // Act
    await click(button("Search connections"));

    // Assert
    expect(useApp.getState().searching).toBe(true);
  });

  it("hides the saved queries when there are none", async () => {
    // Act
    await render();

    // Assert
    expect(section("Pick up where you left off")).toBeNull();
  });

  it("lists the saved queries", async () => {
    // Arrange
    listSaved.mockResolvedValue({
      queries: [{ id: "q", name: "Paid orders", folder: "", connectionId: "a", connectionName: "shop_dev", sql: "SELECT 1", favorite: false, lastRunAt: null }],
      folders: [],
    });

    // Act
    await render();

    // Assert
    expect(section("Pick up where you left off")?.textContent).toContain("Paid orders");
  });

  it("hides what needs attention when there is nothing to report", async () => {
    // Act
    await render();

    // Assert
    expect(section("Needs attention")).toBeNull();
  });

  it("opens the backup screen to back up an outdated database", async () => {
    // Arrange
    listBackups.mockResolvedValue({ folder: "/backups", backups: [old] });
    await render();

    // Act
    await click(button("Back up"));

    // Assert
    expect(useApp.getState().screen.name).toBe("backup");
  });

  it("opens the profiler on the database with slow queries", async () => {
    // Arrange
    useProfiler.setState({
      target: "a/localhost:5432/reports",
      snapshot: {
        status: "ready", hidden: 0, connections: 1, maxConnections: 100,
        statements: [{ id: "s", calls: 1, totalMs: 64, maxMs: 64, rows: 1, query: "SELECT 1" }],
      },
    });
    await render();

    // Act
    await click(button("Profile"));

    // Assert
    expect([useApp.getState().screen.name, useApp.getState().databases.a]).toEqual(["profiler", "reports"]);
  });

  it("opens the backups of a verified one", async () => {
    // Arrange
    listBackups.mockResolvedValue({ folder: "/backups", backups: [{ ...old, createdAt: Date.now(), check: "verified" }] });
    await render();

    // Act
    await click(button("Open"));

    // Assert
    expect(useApp.getState().screen.name).toBe("backup");
  });

  it("stays on the connection error when the database to back up does not open", async () => {
    // Arrange
    listBackups.mockResolvedValue({ folder: "/backups", backups: [old] });
    connect.mockRejectedValueOnce("refused");
    await render();

    // Act
    await click(button("Back up"));

    // Assert
    expect(useApp.getState().screen.name).toBe("workspace");
  });
});
