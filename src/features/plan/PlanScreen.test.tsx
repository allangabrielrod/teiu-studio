// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => ({ kind: "other", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { PlanScreen } = await import("./PlanScreen");

let host: HTMLElement;
let root: Root;

describe("PlanScreen", () => {
  beforeEach(() => {
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
    vi.restoreAllMocks();
  });

  it("shows the elapsed time while EXPLAIN ANALYZE runs", async () => {
    // Arrange
    const { tabId } = useApp.getState();
    vi.spyOn(performance, "now").mockReturnValue(3500);
    useApp.setState({
      connections: [{ id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
      activeId: "a",
      connected: { a: true },
      selection: "SELECT 1",
      plans: { [tabId]: { seq: 1, connectionId: "a", sql: "SELECT 1", status: "running", startedAt: 1000 } },
    });

    // Act
    await act(async () => root.render(<PlanScreen />));

    // Assert
    expect(host.textContent).toContain("2.5 s");
  });

  it("says why a MySQL plan was only estimated", async () => {
    // Arrange
    const { tabId } = useApp.getState();
    useApp.setState({
      connections: [{ id: "a", name: "a", engine: "mysql", host: "h", port: 3306, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
      activeId: "a",
      connected: { a: true },
      selection: "DELETE FROM t",
      plans: { [tabId]: { seq: 2, connectionId: "a", sql: "DELETE FROM t", status: "done", startedAt: 0, plan: { mysql: { estimated: "write", root: { operation: "Delete from t" } } } } },
    });

    // Act
    await act(async () => root.render(<PlanScreen />));

    // Assert
    expect(host.textContent).toContain("the statement was not run");
  });

  it("says why a SQL Server plan was only estimated", async () => {
    // Arrange
    const { tabId } = useApp.getState();
    useApp.setState({
      connections: [{ id: "a", name: "a", engine: "sqlserver", host: "h", port: 1433, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
      activeId: "a",
      connected: { a: true },
      selection: "DELETE FROM t",
      plans: { [tabId]: { seq: 3, connectionId: "a", sql: "DELETE FROM t", status: "done", startedAt: 0, plan: { sqlserver: { estimated: "write", xml: null } } } },
    });

    // Act
    await act(async () => root.render(<PlanScreen />));

    // Assert
    expect(host.textContent).toContain("SQL Server measures only queries here");
  });
});
