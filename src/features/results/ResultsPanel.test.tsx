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
  await act(async () => createRoot(host).render(<ResultsPanel mode="split" setMode={() => {}} />));

  // Act
  await act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Profile")!.click());

  // Assert
  expect(host.textContent).toContain("First result after12 ms");
});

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
