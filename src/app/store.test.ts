import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const connect = vi.fn();
const trustHostKey = vi.fn();
const disconnectIfIdle = vi.fn();
const explainQuery = vi.fn();
const clearHistory = vi.fn(async () => {});
const runQuery = vi.fn(async () => ({ status: "done" }));
const saveQuery = vi.fn();
const markSavedRun = vi.fn(async () => {});
const duplicateConnection = vi.fn(async () => {});
vi.mock("../ipc", () => ({
  api: { connect, trustHostKey, disconnectIfIdle, disconnect: vi.fn(async () => {}), explainQuery, clearHistory, runQuery, saveQuery, markSavedRun, duplicateConnection, listConnections: vi.fn(async () => []), completion: vi.fn(async () => []) },
  toDbError: (e: unknown) => ({ kind: "connection", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { useApp } = await import("./store");
const { defaults, usePreferences } = await import("../features/settings/preferences");
const { useTables, emptyTable } = await import("../features/table/store");

describe("duplicate", () => {
  afterEach(() => useApp.setState({ language: "en-US", connections: [] }));

  it("names the copy in the interface's language", async () => {
    // Arrange
    useApp.setState({ language: "pt-BR", connections: [{ id: "a", name: "shop_dev" } as never] });

    // Act
    await useApp.getState().duplicate("a");

    // Assert
    expect(duplicateConnection).toHaveBeenCalledWith("a", "shop_dev (cópia)");
  });
});

describe("useDatabase", () => {
  beforeEach(() => {
    connect.mockReset();
    useApp.setState({ activeId: "a", connected: { a: true }, writable: { a: true }, databases: {}, runs: {}, connecting: null });
  });

  it("opens a session on the picked database", async () => {
    // Arrange
    connect.mockResolvedValue(undefined);

    // Act
    await useApp.getState().useDatabase("other");

    // Assert
    expect(connect).toHaveBeenCalledWith("a", "other");
  });

  it("remembers the picked database of the connection", async () => {
    // Arrange
    connect.mockResolvedValue(undefined);

    // Act
    await useApp.getState().useDatabase("other");

    // Assert
    expect(useApp.getState().databases).toEqual({ a: "other" });
  });

  it("drops write access on the picked database", async () => {
    // Arrange
    connect.mockResolvedValue(undefined);

    // Act
    await useApp.getState().useDatabase("other");

    // Assert
    expect(useApp.getState().writable).toEqual({});
  });

  it("keeps the current database when the new one cannot be opened", async () => {
    // Arrange
    connect.mockRejectedValue("denied");

    // Act
    await useApp.getState().useDatabase("other");

    // Assert
    expect(useApp.getState()).toMatchObject({ databases: {}, connected: { a: true }, writable: { a: true }, connecting: null });
  });
});

describe("trustHostKey", () => {
  const hostKey = { host: "bastion", port: 22, fingerprint: "SHA256:abc", key: "k" };

  beforeEach(() => {
    connect.mockReset().mockResolvedValue(undefined);
    trustHostKey.mockReset();
    useApp.setState({ activeId: "a", connected: {}, databases: {}, runs: {}, connecting: null });
  });

  it("connects again once the key is recorded", async () => {
    // Arrange
    trustHostKey.mockResolvedValue(undefined);

    // Act
    await useApp.getState().trustHostKey("a", hostKey);

    // Assert
    expect(useApp.getState().connected).toEqual({ a: true });
  });

  it("does not connect when the key cannot be recorded", async () => {
    // Arrange
    trustHostKey.mockRejectedValue("changed");

    // Act
    await useApp.getState().trustHostKey("a", hostKey);

    // Assert
    expect(connect).not.toHaveBeenCalled();
  });
});

describe("run", () => {
  beforeEach(() => {
    runQuery.mockClear();
    usePreferences.setState({ values: defaults });
    useApp.setState({ activeId: "a", connected: { a: true }, runs: {}, plans: {}, tabId: 1 });
  });

  it("keeps as many rows as the row limit says", async () => {
    // Arrange
    usePreferences.getState().set("rowLimit", 100);

    // Act
    await useApp.getState().run("select 1");

    // Assert
    expect(runQuery).toHaveBeenCalledWith("a", "select 1", 100, false, 30, expect.any(Function));
  });

  it("sends the SQL as written", async () => {
    // Act
    await useApp.getState().run("select * from orders");

    // Assert
    expect(runQuery).toHaveBeenCalledWith("a", "select * from orders", 1000, false, 30, expect.any(Function));
  });
});

describe("explain", () => {
  beforeEach(() => {
    explainQuery.mockReset();
    useApp.setState({ activeId: "a", connected: { a: true }, runs: {}, plans: {}, tabId: 1 });
  });

  it("waits for confirmation of a destructive statement", async () => {
    // Arrange
    explainQuery.mockResolvedValue({ status: "needsConfirmation", risks: [] });

    // Act
    await useApp.getState().explain("delete from t");

    // Assert
    expect(useApp.getState().plans[1].status).toBe("confirm");
  });

  it("does not mark the statement as confirmed on its own", async () => {
    // Arrange
    explainQuery.mockResolvedValue({ status: "done", plan: [] });

    // Act
    await useApp.getState().explain("delete from t");

    // Assert
    expect(explainQuery).toHaveBeenCalledWith("a", "delete from t", false, 30);
  });

  it("does not start while another statement of the connection runs", async () => {
    // Arrange
    useApp.setState({ plans: { 2: { seq: 0, connectionId: "a", sql: "select 1", status: "running", startedAt: 0 } } });

    // Act
    await useApp.getState().explain("select 2");

    // Assert
    expect(explainQuery).not.toHaveBeenCalled();
  });
});

describe("openQuery", () => {
  beforeEach(() => {
    connect.mockReset();
    useApp.setState({ connections: [], activeId: "a", screen: { name: "history" } });
  });

  it("loads the query into a new editor tab", async () => {
    // Act
    await useApp.getState().openQuery("SELECT 1", "gone");

    // Assert
    const { tabs, tabId, screen } = useApp.getState();
    expect([tabs.find((t) => t.id === tabId)?.sql, screen.name]).toEqual(["SELECT 1", "workspace"]);
  });

  it("stays on the current connection when the query's one was deleted", async () => {
    // Act
    await useApp.getState().openQuery("SELECT 1", "gone");

    // Assert
    expect(useApp.getState().activeId).toBe("a");
  });
});

it("opens the query's connection when it still exists", async () => {
  // Arrange
  connect.mockResolvedValue(undefined);
  useApp.setState({
    connections: [{ id: "b", name: "b", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
    activeId: "a",
    connected: {},
  });

  // Act
  await useApp.getState().openQuery("SELECT 1", "b");

  // Assert
  expect(useApp.getState().activeId).toBe("b");
});

it("announces a history change after a run", async () => {
  // Arrange
  useApp.setState({ activeId: "a", connected: { a: true }, runs: {}, plans: {}, historyVersion: 0 });

  // Act
  await useApp.getState().run("SELECT 1");

  // Assert
  expect(useApp.getState().historyVersion).toBe(1);
});

it("announces a history change after an explain", async () => {
  // Arrange
  explainQuery.mockResolvedValueOnce({ status: "done", plan: [] });
  useApp.setState({ activeId: "a", connected: { a: true }, runs: {}, plans: {}, historyVersion: 0 });

  // Act
  await useApp.getState().explain("SELECT 1");

  // Assert
  expect(useApp.getState().historyVersion).toBe(1);
});

it("announces a history change once an apply ends", () => {
  // Arrange
  useTables.setState({ tables: { orders: { ...emptyTable, applying: true } } });
  useApp.setState({ historyVersion: 0 });

  // Act
  useTables.setState({ tables: { orders: emptyTable } });

  // Assert
  expect(useApp.getState().historyVersion).toBe(1);
});

it("keeps how long the first result took", async () => {
  // Arrange
  useApp.setState({ activeId: "a", connected: { a: true }, runs: {}, plans: {}, tabId: 1 });
  runQuery.mockImplementationOnce(async (...args: unknown[]) => {
    (args[5] as (event: unknown) => void)({ type: "columns", names: ["n"] });
    return { status: "done" };
  });

  // Act
  await useApp.getState().run("SELECT 1");

  // Assert
  expect(useApp.getState().runs[1].firstMs).toEqual(expect.any(Number));
});

it("announces a history change after clearing it", async () => {
  // Arrange
  useApp.setState({ historyVersion: 0 });

  // Act
  await useApp.getState().clearHistory();

  // Assert
  expect(useApp.getState().historyVersion).toBe(1);
});

const query = {
  id: "q", name: "Paid orders", folder: "", connectionId: "gone", connectionName: "old_shop",
  sql: "SELECT 1", favorite: false, lastRunAt: null,
};

describe("saved queries", () => {
  beforeEach(() => {
    saveQuery.mockReset().mockResolvedValue(query);
    markSavedRun.mockClear();
    useApp.setState({
      connections: [], activeId: "a", connected: { a: true }, runs: {}, plans: {},
      tabs: [{ id: 1, label: "query_1.sql", sql: "SELECT 1" }], tabId: 1, saving: null, toast: "",
    });
  });

  it("opens the save dialog for the current tab", () => {
    // Act
    useApp.getState().askSave(true);

    // Assert
    expect(useApp.getState().saving).toBe(1);
  });

  it("does not offer to save an empty tab", () => {
    // Arrange
    useApp.getState().setSql(1, "  ");

    // Act
    useApp.getState().askSave(true);

    // Assert
    expect(useApp.getState().saving).toBeNull();
  });

  it("names the tab after the query it was saved as", async () => {
    // Arrange
    useApp.getState().askSave(true);

    // Act
    await useApp.getState().saveTab({ ...query, id: "" });

    // Assert
    expect(useApp.getState().tabs[0]).toMatchObject({ label: "Paid orders", savedId: "q" });
  });

  it("keeps the dialog open when saving fails", async () => {
    // Arrange
    saveQuery.mockRejectedValue("disk full");
    useApp.getState().askSave(true);

    // Act
    await useApp.getState().saveTab(query);

    // Assert
    expect(useApp.getState().saving).toBe(1);
  });

  it("loads a saved query into a document tab", async () => {
    // Act
    await useApp.getState().openSaved(query);

    // Assert
    const { tabs, tabId } = useApp.getState();
    expect(tabs.find((t) => t.id === tabId)).toMatchObject({ label: "Paid orders", sql: "SELECT 1", savedId: "q" });
  });

  it("returns to the tab that already holds the saved query", async () => {
    // Arrange
    useApp.setState({ tabs: [{ id: 1, label: "Paid orders", sql: "SELECT 2", savedId: "q" }] });

    // Act
    await useApp.getState().openSaved(query);

    // Assert
    expect(useApp.getState().tabs).toHaveLength(1);
  });

  it("opens a saved query on its connection", async () => {
    // Arrange
    connect.mockResolvedValue(undefined);
    useApp.setState({
      connections: [{ id: "b", name: "b", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
    });

    // Act
    await useApp.getState().openSaved({ ...query, connectionId: "b" });

    // Assert
    expect(useApp.getState().activeId).toBe("b");
  });

  it("records a run of a saved query", async () => {
    // Arrange
    useApp.setState({ tabs: [{ id: 1, label: "Paid orders", sql: "SELECT 1", savedId: "q" }] });

    // Act
    await useApp.getState().run("SELECT 1");

    // Assert
    expect(markSavedRun).toHaveBeenCalledWith("q");
  });

  it("records no run for a tab that was never saved", async () => {
    // Act
    await useApp.getState().run("SELECT 1");

    // Assert
    expect(markSavedRun).not.toHaveBeenCalled();
  });
});

describe("the query timeout", () => {
  it("is sent with each run", async () => {
    // Arrange
    runQuery.mockClear();
    useApp.setState({ activeId: "a", connected: { a: true }, runs: {}, plans: {}, tabId: 1 });

    // Act
    await useApp.getState().run("select 1");

    // Assert
    expect(runQuery).toHaveBeenCalledWith("a", "select 1", expect.any(Number), false, 30, expect.any(Function));
  });
});

describe("disconnectIdle", () => {
  const run = { seq: 1, connectionId: "a", status: "done" };

  beforeEach(() => {
    disconnectIfIdle.mockReset();
    useApp.setState({ connections: [], connected: { a: true }, writable: { a: true }, runs: { 1: run as never } });
  });

  it("drops the session that Rust closed", async () => {
    // Arrange
    disconnectIfIdle.mockResolvedValue(true);

    // Act
    await useApp.getState().disconnectIdle("a");

    // Assert
    expect(useApp.getState().connected).toEqual({});
  });

  it("keeps the results on screen", async () => {
    // Arrange
    disconnectIfIdle.mockResolvedValue(true);

    // Act
    await useApp.getState().disconnectIdle("a");

    // Assert
    expect(useApp.getState().runs).toEqual({ 1: run });
  });

  it("stays connected when Rust keeps the session", async () => {
    // Arrange
    disconnectIfIdle.mockResolvedValue(false);

    // Act
    await useApp.getState().disconnectIdle("a");

    // Assert
    expect(useApp.getState().connected).toEqual({ a: true });
  });
});
