// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => ({ kind: "other", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { ResultsPanel } = await import("./ResultsPanel");
const { startRun } = await import("./run");

it("shows what to check under a failed connection", async () => {
  // Arrange
  useApp.setState({
    connections: [{ id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
    activeId: "a",
    connectError: { kind: "connection", message: "db error", detail: null, hint: "Check the host name.", line: null },
    language: "pt-BR",
  });
  const root = createRoot(document.body);

  // Act
  await act(async () => root.render(<ResultsPanel mode="split" setMode={() => {}} />));

  // Assert
  expect(document.body.textContent).toContain("Verifique o nome do servidor.");
});

async function renderAffected(destructive: boolean) {
  const run = { ...startRun(1, "a", "DELETE FROM t", 0), status: "done" as const, affected: 3, destructive };
  useApp.setState({ activeId: "a", connected: { a: true }, connectError: null, tabId: 1, runs: { 1: run }, language: "en-US" });
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () => createRoot(host).render(<ResultsPanel mode="split" setMode={() => {}} />));
  return host;
}

const openBackups = (host: HTMLElement) => [...host.querySelectorAll("button")].find((b) => b.textContent === "Open backups");

it("offers the backups after a confirmed destructive statement", async () => {
  // Act
  const host = await renderAffected(true);

  // Assert
  expect(openBackups(host)).toBeDefined();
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
