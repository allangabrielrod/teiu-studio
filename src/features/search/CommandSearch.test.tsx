// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Library, Profile, SavedQuery } from "../../ipc";

const profile: Profile = {
  id: "c1", name: "shop_dev", host: "localhost", port: 5432, database: "shop_dev", user: "teiu",
  ssl: "off", environment: "development", readOnly: false,
};
const paid: SavedQuery = {
  id: "q1", name: "Paid orders", folder: "", connectionId: "gone", connectionName: "old_shop",
  sql: "SELECT 1", favorite: false, lastRunAt: null,
};

const connect = vi.fn(async () => {});
const listConnections = vi.fn<() => Promise<Profile[]>>();
const listSaved = vi.fn<() => Promise<Library>>();
const completion = vi.fn(async () => []);
const tableRows = vi.fn(async () => ({ columns: [], primaryKey: [], rows: [], clipped: [], truncated: false }));
vi.mock("../../ipc", () => ({
  api: { connect, listConnections, listSaved, completion, tableRows, onOpenedFiles: () => () => {}, onFilesDragged: () => () => {} },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { App } = await import("../../app/App");

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<App />));
const press = (key: string, ctrlKey = false) =>
  act(async () => {
    (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent("keydown", { key, ctrlKey, bubbles: true, cancelable: true }));
  });
const openSearch = () => press("k", true);
/** The workspace is loaded on demand, so its editor appears after the app does. */
const findEditor = () =>
  vi.waitFor(() => {
    const editor = host.querySelector<HTMLElement>(".cm-content");
    expect(editor).not.toBeNull();
    return editor!;
  }, { timeout: 5000 });
const type = (value: string) =>
  act(async () => {
    const input = host.querySelector<HTMLInputElement>(".palbox input")!;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
const palette = () => host.querySelector(".palbox");
const options = () => [...host.querySelectorAll(".palbox [role=option]")];
const texts = () => options().map((o) => o.textContent);
const chosen = () => host.querySelector(".palbox [aria-selected=true]")?.textContent;

describe("CommandSearch", () => {
  beforeEach(() => {
    listConnections.mockReset().mockResolvedValue([profile]);
    listSaved.mockReset().mockResolvedValue({ queries: [paid], folders: [] });
    useApp.setState({
      loaded: false, connections: [], screen: { name: "workspace" }, activeId: null, connected: {},
      completion: {}, searching: false, deleting: null,
      tabs: [{ id: 1, label: "query_1.sql", sql: "" }], tabId: 1,
    });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("opens with Ctrl K while the editor has the focus", async () => {
    // Arrange
    await render();
    (await findEditor()).focus();

    // Act
    await openSearch();

    // Assert
    expect(document.activeElement).toBe(host.querySelector(".palbox input"));
  });

  it("opens from the field in the top bar", async () => {
    // Arrange
    await render();

    // Act
    await act(async () => host.querySelector<HTMLElement>(".find")!.click());

    // Assert
    expect(palette()).not.toBeNull();
  });

  it("opens on the welcome screen", async () => {
    // Arrange
    listConnections.mockResolvedValue([]);
    await render();

    // Act
    await openSearch();

    // Assert
    expect(palette()).not.toBeNull();
  });

  it("does not open behind a dialog", async () => {
    // Arrange
    await render();
    await act(async () => useApp.getState().askDelete("c1"));

    // Act
    await openSearch();

    // Assert
    expect(palette()).toBeNull();
  });

  it("closes when a dialog appears over it", async () => {
    // Arrange
    await render();
    await openSearch();
    await act(async () => useApp.getState().askDelete("c1"));

    // Act
    await press("Enter");

    // Assert
    expect(palette()).toBeNull();
  });

  it("closes with Esc", async () => {
    // Arrange
    await render();
    await openSearch();

    // Act
    await press("Escape");

    // Assert
    expect(palette()).toBeNull();
  });

  it("closes with Ctrl K", async () => {
    // Arrange
    await render();
    await openSearch();

    // Act
    await openSearch();

    // Assert
    expect(palette()).toBeNull();
  });

  it("gives the focus back to the editor when dismissed", async () => {
    // Arrange
    await render();
    const editor = await findEditor();
    editor.focus();
    await openSearch();

    // Act
    await press("Escape");

    // Assert
    expect(document.activeElement).toBe(editor);
  });

  it("keeps the other shortcuts from acting behind it", async () => {
    // Arrange
    await render();
    await openSearch();

    // Act
    await press("t", true);

    // Assert
    expect(useApp.getState().tabs).toHaveLength(1);
  });

  it("shows the kind of each result", async () => {
    // Arrange
    await render();

    // Act
    await openSearch();

    // Assert
    expect(texts().slice(0, 3)).toEqual(["shop_devConnection", "Paid ordersSaved query", "New queryCommand"]);
  });

  it("lists the tables of the current connection without its views", async () => {
    // Arrange
    await render();
    const column = { columns: [] };
    useApp.setState({
      activeId: "c1",
      completion: { c1: [{ ...column, schema: "public", table: "orders", view: false }, { ...column, schema: "public", table: "paid_orders", view: true }] },
    });
    await openSearch();

    // Act
    await type("table");

    // Assert
    expect(texts()).toEqual(["ordersTable"]);
  });

  it("offers only the commands whose screen exists", async () => {
    // Arrange
    const { screens } = await import("../../app/screens");
    delete screens.mcp;
    await render();
    await openSearch();

    // Act
    await type("command");

    // Assert
    expect(texts().join()).not.toContain("AI access");
  });

  it("says when nothing matches", async () => {
    // Arrange
    await render();
    await openSearch();

    // Act
    await type("zzz");

    // Assert
    expect(palette()!.textContent).toContain("Nothing matches.");
  });

  it("chooses the next result with the down arrow", async () => {
    // Arrange
    await render();
    await openSearch();

    // Act
    await press("ArrowDown");

    // Assert
    expect(chosen()).toBe("Paid ordersSaved query");
  });

  it("goes from the first result to the last with the up arrow", async () => {
    // Arrange
    await render();
    await openSearch();

    // Act
    await press("ArrowUp");

    // Assert
    expect(chosen()).toBe(texts()[options().length - 1]);
  });

  it("opens the chosen result with Enter", async () => {
    // Arrange
    await render();
    await openSearch();
    await type("paid");

    // Act
    await press("Enter");

    // Assert
    const { tabs, tabId } = useApp.getState();
    expect(tabs.find((t) => t.id === tabId)?.sql).toBe("SELECT 1");
  });

  it("opens the result that is clicked", async () => {
    // Arrange
    await render();
    await openSearch();
    await type("settings");

    // Act
    await act(async () => (options()[0] as HTMLElement).click());

    // Assert
    expect(useApp.getState().screen.name).toBe("settings");
  });
});
