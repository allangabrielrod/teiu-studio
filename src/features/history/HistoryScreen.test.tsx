// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HistoryEntry } from "../../ipc";

const listHistory = vi.fn<() => Promise<HistoryEntry[]>>();
const clearHistory = vi.fn(async () => {});
vi.mock("../../ipc", () => ({
  api: { listHistory, clearHistory },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { HistoryScreen } = await import("./HistoryScreen");

const entry: HistoryEntry = {
  id: "1", connectionId: "gone", connectionName: "old_shop", sql: "SELECT 1", startedAt: 0, durationMs: 3,
};

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<HistoryScreen />));
const button = (name: string, within: ParentNode = host) =>
  [...within.querySelectorAll("button")].find((b) => b.textContent === name)!;
const click = (element: HTMLElement) => act(async () => element.click());

describe("HistoryScreen", () => {
  beforeEach(() => {
    listHistory.mockReset().mockResolvedValue([entry]);
    clearHistory.mockClear();
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("says there is no history yet when nothing was run", async () => {
    // Arrange
    listHistory.mockResolvedValue([]);

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("No history yet");
  });

  it("shows the stored name of a deleted connection", async () => {
    // Act
    await render();

    // Assert
    expect(host.querySelector("tbody")!.textContent).toContain("old_shop");
  });

  it("opens the query of the chosen row", async () => {
    // Arrange
    await render();

    // Act
    await click(button("Open"));

    // Assert
    const { tabs, tabId } = useApp.getState();
    expect(tabs.find((t) => t.id === tabId)?.sql).toBe("SELECT 1");
  });

  it("asks before clearing the history", async () => {
    // Arrange
    await render();

    // Act
    await click(button("Clear history"));

    // Assert
    expect([host.querySelector("[role=alertdialog] h2")?.textContent, clearHistory.mock.calls.length])
      .toEqual(["Clear query history?", 0]);
  });

  it("clears the history once confirmed", async () => {
    // Arrange
    await render();
    await click(button("Clear history"));

    // Act
    await click(button("Clear history", host.querySelector("[role=alertdialog]")!));

    // Assert
    expect(clearHistory).toHaveBeenCalledOnce();
  });

  it("keeps the history when the confirmation is cancelled", async () => {
    // Arrange
    await render();
    await click(button("Clear history"));

    // Act
    await click(button("Cancel"));

    // Assert
    expect(clearHistory).not.toHaveBeenCalled();
  });
});
