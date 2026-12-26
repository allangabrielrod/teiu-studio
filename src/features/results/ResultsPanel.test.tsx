// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { useBackup } from "../backup/backup";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => ({ kind: "other", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { ResultsPanel } = await import("./ResultsPanel");
const { startRun } = await import("./run");
type Run = import("./run").Run;

const roots: Root[] = [];
const mount = (host: Element) => {
  const root = createRoot(host);
  roots.push(root);
  return root;
};
afterEach(() => {
  act(() => roots.splice(0).forEach((root) => root.unmount()));
  document.body.innerHTML = "";
});

it("shows the timing of the last run in the Profile tab", async () => {
  // Arrange
  const { tabId } = useApp.getState();
  useApp.setState({
    connections: [{ id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
    activeId: "a",
    connected: { a: true },
    runs: { [tabId]: { ...startRun(1, "a", "SELECT 1", 0), status: "done", elapsedMs: 25, firstMs: 12 } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () => mount(host).render(<ResultsPanel mode="split" setMode={() => {}} />));

  // Act
  await act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Profile")!.click());

  // Assert
  expect(host.textContent).toContain("First result after12 ms");
});

it("shows the Profile state for a tab without a finished run", async () => {
  // Arrange
  useApp.setState({
    connections: [{ id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
    activeId: "a",
    connected: { a: true },
    runs: {},
    language: "en-US",
  });
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () => mount(host).render(<ResultsPanel mode="split" setMode={() => {}} />));

  // Act
  await act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Profile")!.click());

  // Assert
  expect(host.textContent).toContain("shows here after a query succeeds");
});

it("shows what to check under a failed connection", async () => {
  // Arrange
  useApp.setState({
    connections: [{ id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
    activeId: "a",
    connectError: { kind: "connection", message: "db error", detail: null, hint: "Check the host name.", line: null },
    language: "pt-BR",
  });
  const root = mount(document.body);

  // Act
  await act(async () => root.render(<ResultsPanel mode="split" setMode={() => {}} />));

  // Assert
  expect(document.body.textContent).toContain("Verifique o nome do servidor.");
});

async function renderAffected(destructive: boolean, returned: Partial<Run> = {}) {
  const run = { ...startRun(1, "a", "DELETE FROM t", 0), status: "done" as const, affected: 3, destructive, ...returned };
  useApp.setState({ activeId: "a", connected: { a: true }, connectError: null, tabId: 1, runs: { 1: run }, language: "en-US" });
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () => mount(host).render(<ResultsPanel mode="split" setMode={() => {}} />));
  return host;
}

const openBackups = (host: HTMLElement) => [...host.querySelectorAll("button")].find((b) => b.textContent === "Open backups");

it("offers the backups after a confirmed destructive statement", async () => {
  // Act
  const host = await renderAffected(true);

  // Assert
  expect(openBackups(host)).toBeDefined();
});

it("offers the backups after a destructive statement that returns rows", async () => {
  // Act
  const host = await renderAffected(true, { columns: ["id"], rows: [["1"]] });

  // Assert
  expect(openBackups(host)).toBeDefined();
});

it("offers the backups after a destructive statement that returns an empty result", async () => {
  // Act
  const host = await renderAffected(true, { columns: ["id"], rows: [] });

  // Assert
  expect(openBackups(host)).toBeDefined();
});

it("opens the full backups, which restore, from the offer", async () => {
  // Arrange
  const host = await renderAffected(true);
  useBackup.setState({ tab: "dump" });

  // Act
  await act(async () => openBackups(host)!.click());

  // Assert
  expect(useBackup.getState().tab).toBe("full");
});

it("does not offer the backups over the rows of an ordinary query", async () => {
  // Act
  const host = await renderAffected(false, { columns: ["id"], rows: [["1"]] });

  // Assert
  expect(openBackups(host)).toBeUndefined();
});

it("does not offer the backups after an ordinary write", async () => {
  // Act
  const host = await renderAffected(false);

  // Assert
  expect(openBackups(host)).toBeUndefined();
});

it("opens the backup screen from the offer", async () => {
  // Arrange
  const host = await renderAffected(true);

  // Act
  await act(async () => openBackups(host)!.click());

  // Assert
  expect(useApp.getState().screen).toEqual({ name: "backup" });
});

it("says when the query timeout cancelled a query", async () => {
  // Arrange
  const error = { kind: "cancelled", message: "ERROR", detail: null, hint: "It ran longer than the query timeout in Settings.", line: null };
  useApp.setState({
    connectError: null,
    connected: { a: true },
    runs: { 1: { seq: 1, connectionId: "a", sql: "s", status: "failed", error, rows: [], elapsedMs: 0 } as never },
    tabId: 1,
    language: "en-US",
  });
  const host = document.createElement("div");
  const root = mount(host);

  // Act
  await act(async () => root.render(<ResultsPanel mode="split" setMode={() => {}} />));

  // Assert
  expect(host.textContent).toContain("longer than the query timeout");
});

it("does not count the rows a Cassandra write changed", async () => {
  // Arrange
  const { tabId } = useApp.getState();
  useApp.setState({
    connections: [{ id: "a", name: "a", engine: "cassandra", host: "h", port: 9042, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
    activeId: "a",
    connected: { a: true },
    connectError: null,
    language: "en-US",
    runs: { [tabId]: { ...startRun(1, "a", "INSERT INTO t (a) VALUES (1)", 0), status: "done" } },
  });
  const root = mount(document.body);

  // Act
  await act(async () => root.render(<ResultsPanel mode="split" setMode={() => {}} />));

  // Assert
  expect(document.body.textContent).toContain("Cassandra does not say how many rows changed.");
});
