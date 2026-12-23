// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Library, SavedQuery } from "../../ipc";

const listSaved = vi.fn<() => Promise<Library>>();
const saveQuery = vi.fn(async (query: SavedQuery) => query);
const createFolder = vi.fn(async (_name: string) => {});
vi.mock("../../ipc", () => ({
  api: { listSaved, saveQuery, createFolder },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { SavedScreen } = await import("./SavedScreen");

const paid: SavedQuery = {
  id: "1", name: "Paid orders", folder: "Reports", connectionId: "gone", connectionName: "old_shop",
  sql: "SELECT 1", favorite: true, lastRunAt: null,
};
const sizes: SavedQuery = { ...paid, id: "2", name: "Table sizes", folder: "", sql: "SELECT 2", favorite: false };

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<SavedScreen />));
const button = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!;
const click = (element: Element) => act(async () => (element as HTMLElement).click());
const type = (input: HTMLInputElement, value: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });

describe("SavedScreen", () => {
  beforeEach(() => {
    listSaved.mockReset().mockResolvedValue({ queries: [paid, sizes], folders: ["Reports"] });
    saveQuery.mockClear();
    createFolder.mockClear();
    useApp.setState({ connections: [], tabs: [{ id: 1, label: "query_1.sql", sql: "" }], tabId: 1 });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("says there are no saved queries yet", async () => {
    // Arrange
    listSaved.mockResolvedValue({ queries: [], folders: [] });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("No saved queries yet");
  });

  it("counts the queries of each folder", async () => {
    // Act
    await render();

    // Assert
    expect([...host.querySelectorAll(".side .item")].map((i) => i.textContent)).toEqual(["All saved2", "Reports1"]);
  });

  it("shows the stored name of a deleted connection", async () => {
    // Act
    await render();

    // Assert
    expect(host.querySelector("tbody")!.textContent).toContain("old_shop");
  });

  it("marks a favorite with a filled star", async () => {
    // Act
    await render();

    // Assert
    expect([...host.querySelectorAll(".star")].map((s) => s.textContent)).toEqual(["★", "☆"]);
  });

  it("stores a query marked as favorite", async () => {
    // Arrange
    await render();

    // Act
    await click(host.querySelectorAll(".star")[1]);

    // Assert
    expect(saveQuery).toHaveBeenCalledWith({ ...sizes, favorite: true });
  });

  it("previews the selected query", async () => {
    // Arrange
    await render();

    // Act
    await click(button("Table sizes"));

    // Assert
    expect(host.querySelector(".preview .cm-content")!.textContent).toBe("SELECT 2");
  });

  it("previews a query that cannot be edited", async () => {
    // Act
    await render();

    // Assert
    expect(host.querySelector(".preview .cm-content")!.getAttribute("contenteditable")).toBe("false");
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

  it("starts a new query in the workspace", async () => {
    // Arrange
    await render();

    // Act
    await click(button("New query"));

    // Assert
    const { tabs, screen } = useApp.getState();
    expect([tabs.length, screen.name]).toEqual([2, "workspace"]);
  });

  it("creates the folder typed in the form", async () => {
    // Arrange
    await render();
    await click(button("New folder"));
    await type(host.querySelector<HTMLInputElement>(".dlg input")!, " Maintenance ");

    // Act
    await click(button("Create"));

    // Assert
    expect(createFolder).toHaveBeenCalledWith("Maintenance");
  });
});
