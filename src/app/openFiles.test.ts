import { beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenedFile, Profile } from "../ipc";

const runQuery = vi.fn();
vi.mock("../ipc", () => ({
  api: { runQuery },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { useApp } = await import("./store");
const { useObjects } = await import("../features/objects/store");

const profile: Profile = {
  id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false,
};
const file: OpenedFile = { status: "opened", path: "/q/drop.sql", name: "drop.sql", text: "DROP TABLE orders;" };
const open = (files: OpenedFile[]) => useApp.getState().openFiles(files);
const sql = () => useApp.getState().tabs.map((t) => t.sql);

describe("opening files", () => {
  beforeEach(() => {
    runQuery.mockReset();
    useApp.setState({
      connections: [profile], activeId: "a", connected: { a: true }, screen: { name: "history" }, toast: "",
      tabs: [{ id: 1, label: "query_1.sql", sql: "SELECT 1" }], tabId: 1, runs: {},
    });
  });

  it("runs nothing, even on an open connection", () => {
    // Act
    open([file]);

    // Assert
    expect(runQuery).not.toHaveBeenCalled();
    expect(useApp.getState().runs).toEqual({});
  });

  it("loads each file into its own tab, keeping the tabs there were", () => {
    // Act
    open([file, { ...file, path: "/q/b.sql", text: "SELECT 2" }]);

    // Assert
    expect(sql()).toEqual(["SELECT 1", "DROP TABLE orders;", "SELECT 2"]);
  });

  it("picks the tab that already shows the file", () => {
    // Arrange
    open([file]);
    const shown = useApp.getState().tabId;
    useApp.getState().pickTab(1);

    // Act
    open([file]);

    // Assert
    expect(useApp.getState().tabId).toBe(shown);
    expect(sql()).toHaveLength(2);
  });

  it("keeps the text of a tab that was edited since the file was opened", () => {
    // Arrange
    open([file]);
    useApp.getState().setSql(useApp.getState().tabId, "edited");

    // Act
    open([file]);

    // Assert
    expect(sql()).toEqual(["SELECT 1", "edited", "DROP TABLE orders;"]);
  });

  it("shows the file instead of the object tab that was open", () => {
    // Arrange
    useObjects.setState({ activeId: "orders" });

    // Act
    open([file]);

    // Assert
    expect(useObjects.getState().activeId).toBeNull();
  });

  it("says why a file was refused and opens no tab for it", () => {
    // Act
    open([{ status: "refused", error: { kind: "other", message: "{0} is not UTF-8 text", args: ["a.sql"] } as never }]);

    // Assert
    expect(useApp.getState().toast).toBe("a.sql is not UTF-8 text");
    expect(sql()).toHaveLength(1);
    expect(useApp.getState().screen.name).toBe("history");
  });

  it("stays on a connection form, so that what was typed is not lost", () => {
    // Arrange
    useApp.setState({ screen: { name: "form", id: null } });

    // Act
    open([file]);

    // Assert
    expect(useApp.getState().screen.name).toBe("form");
  });

  it("leaves a connection that has no editor", () => {
    // Arrange
    useApp.setState({ connections: [{ ...profile, engine: "mongodb" }] });

    // Act
    open([file]);

    // Assert
    expect(useApp.getState().activeId).toBeNull();
  });
});

describe("closing tabs", () => {
  beforeEach(() => {
    useApp.setState({ tabs: [{ id: 1, label: "query_1.sql", sql: "SELECT 1" }], tabId: 1, selection: "SELECT", runs: {}, plans: {} });
  });

  it("can close the last one", () => {
    // Act
    useApp.getState().closeTab(1);

    // Assert
    expect(useApp.getState().tabs).toEqual([]);
  });

  it("forgets the selection with the last one", () => {
    // Act
    useApp.getState().closeTab(1);

    // Assert
    expect(useApp.getState().selection).toBe("");
  });
});
