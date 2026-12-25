// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StatsSnapshot } from "../../ipc";

const snapshot = vi.fn();
vi.mock("../../ipc", () => ({
  api: { profileSnapshot: (id: string) => snapshot(id) },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useProfiler } = await import("./store");
const { ProfilerScreen } = await import("./ProfilerScreen");

const ready = (query: string): StatsSnapshot => ({
  status: "ready",
  statements: [{ id: "a", calls: 1, totalMs: 50, maxMs: 50, rows: 1, query }],
  hidden: 0,
  connections: 6,
  maxConnections: 100,
});

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<ProfilerScreen />));
const click = (name: string) =>
  act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!.click());

describe("ProfilerScreen", () => {
  beforeEach(() => {
    snapshot.mockReset();
    useProfiler.getState().watch("");
    useApp.setState({
      connections: [{ id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
      activeId: "a",
      connected: { a: true },
      screen: { name: "profiler" },
    });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("says how to install the extension when the database lacks it", async () => {
    // Arrange
    snapshot.mockResolvedValue({ status: "notInstalled" });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("CREATE EXTENSION pg_stat_statements;");
  });

  it("says how to load the library when the server did not", async () => {
    // Arrange
    snapshot.mockResolvedValue({ status: "notLoaded" });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("shared_preload_libraries = 'pg_stat_statements'");
  });

  const onMysql = () =>
    useApp.setState((s) => ({ connections: s.connections.map((c) => ({ ...c, engine: "mysql" })) }));

  it("says when MySQL has performance_schema turned off", async () => {
    // Arrange
    onMysql();
    snapshot.mockResolvedValue({ status: "performanceSchemaOff" });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("performance_schema is turned off on this server.");
  });

  it("says how to collect the digests when MySQL does not", async () => {
    // Arrange
    onMysql();
    snapshot.mockResolvedValue({ status: "digestsOff" });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("UPDATE performance_schema.setup_consumers");
  });

  it("says which grant lets a SQL Server user read the statistics", async () => {
    // Arrange
    onMysql();
    useApp.setState((s) => ({ connections: s.connections.map((c) => ({ ...c, engine: "sqlserver" as const })) }));
    snapshot.mockResolvedValue({ status: "noPrivilege" });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("GRANT VIEW SERVER PERFORMANCE STATE TO [u];");
  });

  it("says which grants let an Oracle user read the statistics", async () => {
    // Arrange
    useApp.setState((s) => ({ connections: s.connections.map((c) => ({ ...c, engine: "oracle" as const })) }));
    snapshot.mockResolvedValue({ status: "noPrivilege" });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("GRANT SELECT ON sys.v_$sqlarea TO u;");
  });

  it("says which grant lets the user read the digests", async () => {
    // Arrange
    onMysql();
    snapshot.mockResolvedValue({ status: "noPrivilege" });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("GRANT SELECT ON performance_schema.events_statements_summary_by_digest TO 'u'@'%';");
  });

  it("offers the planner for a MySQL query", async () => {
    // Arrange
    onMysql();
    snapshot.mockResolvedValue(ready("SELECT 1"));

    // Act
    await render();

    // Assert
    expect([...host.querySelectorAll("button")].map((b) => b.textContent)).toContain("Explain");
  });

  it("shows the connections in use", async () => {
    // Arrange
    snapshot.mockResolvedValue(ready("SELECT 1"));

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("6 / 100");
  });

  it("opens the planner for a slow query", async () => {
    // Arrange
    snapshot.mockResolvedValue(ready("SELECT now()"));
    await render();

    // Act
    await click("Explain");

    // Assert
    expect(useApp.getState().screen).toEqual({ name: "plan" });
  });

  it("stays in the editor for a query that still needs values", async () => {
    // Arrange
    snapshot.mockResolvedValue(ready("SELECT * FROM t WHERE id = $1"));
    await render();

    // Act
    await click("Explain");

    // Assert
    expect(useApp.getState().screen).toEqual({ name: "workspace" });
  });

  it("stops reading while paused", async () => {
    // Arrange
    vi.useFakeTimers();
    snapshot.mockResolvedValue(ready("SELECT 1"));
    await render();
    await click("Pause");
    snapshot.mockClear();

    // Act
    await act(async () => void vi.advanceTimersByTime(60_000));

    // Assert
    expect(snapshot).not.toHaveBeenCalled();
    vi.useRealTimers();
  });

  it("describes which minutes of the chart were slow", async () => {
    // Arrange
    useProfiler.setState({ target: "a/h:5432/d", samples: [{ at: Date.now() - 120_000, spanMs: 5000, calls: 1, totalMs: 80 }] });
    snapshot.mockResolvedValue(ready("SELECT 1"));

    // Act
    await render();

    // Assert
    expect(host.querySelector('[role="img"]')!.getAttribute("aria-label")).toBe(
      "Mean latency per minute, peaking at 80 ms. Above 40 ms: 2 min ago",
    );
  });

  it("says that it is measuring while the chart has no point", async () => {
    // Arrange
    snapshot.mockResolvedValue(ready("SELECT 1"));

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("Measuring. The first points appear in a few seconds.");
  });
});
