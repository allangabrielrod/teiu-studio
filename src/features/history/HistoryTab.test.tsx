// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HistoryEntry } from "../../ipc";

const entry = (connectionId: string, sql: string): HistoryEntry => ({
  id: sql, connectionId, connectionName: connectionId, sql, startedAt: 0, durationMs: 1,
});
vi.mock("../../ipc", () => ({
  api: { listHistory: async () => [entry("a", "SELECT 'mine'"), entry("b", "SELECT 'other'")] },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { startRun } = await import("../results/run");
const { ResultsPanel } = await import("../results/ResultsPanel");

let host: HTMLElement;
let root: Root;
const setMode = vi.fn();
const render = (mode: "split" | "hidden" = "split") =>
  act(async () => root.render(<ResultsPanel mode={mode} setMode={setMode} />));
const click = (name: string) =>
  act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!.click());

describe("History view tab", () => {
  beforeEach(() => {
    setMode.mockClear();
    useApp.setState({
      connections: [{ id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
      activeId: "a",
      connected: { a: true },
      runs: {},
    });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("lists only what was run on the current connection", async () => {
    // Arrange
    await render();

    // Act
    await click("History");

    // Assert
    expect([...host.querySelectorAll("td.query")].map((td) => td.textContent)).toEqual(["SELECT 'mine'"]);
  });

  it("brings back a hidden panel", async () => {
    // Arrange
    await render("hidden");

    // Act
    await click("History");

    // Assert
    expect(setMode).toHaveBeenCalledWith("split");
  });

  it("gives way to the results when a query starts", async () => {
    // Arrange
    await render();
    await click("History");

    // Act
    await act(async () => useApp.setState({ runs: { [useApp.getState().tabId]: startRun(1, "a", "SELECT 1", 0) } }));

    // Assert
    expect(host.textContent).toContain("Running query…");
  });
});
