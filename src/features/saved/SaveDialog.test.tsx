// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Library, SavedQuery } from "../../ipc";

const listSaved = vi.fn<() => Promise<Library>>();
const saveQuery = vi.fn(async (query: SavedQuery) => query);
vi.mock("../../ipc", () => ({
  api: { listSaved, saveQuery },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { SaveDialog } = await import("./SaveDialog");

const stored: SavedQuery = {
  id: "q", name: "Paid orders", folder: "Reports", connectionId: "b", connectionName: "shop_dev",
  sql: "SELECT 1", favorite: true, lastRunAt: 5,
};

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<SaveDialog />));
const save = () => act(async () => host.querySelector<HTMLButtonElement>("[type=submit]")!.click());

describe("SaveDialog", () => {
  beforeEach(() => {
    listSaved.mockReset().mockResolvedValue({ queries: [stored], folders: ["Reports"] });
    saveQuery.mockClear();
    useApp.setState({
      connections: [{ id: "b", name: "shop_dev", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
      activeId: "b",
      tabs: [{ id: 1, label: "Paid orders", sql: "SELECT 2", savedId: "q" }],
      saving: 1,
    });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("saves the tab over the query it came from", async () => {
    // Arrange
    await render();

    // Act
    await save();

    // Assert
    expect(saveQuery).toHaveBeenCalledWith({ ...stored, sql: "SELECT 2" });
  });

  it("does not save a new query without a name", async () => {
    // Arrange
    useApp.setState({ tabs: [{ id: 1, label: "query_1.sql", sql: "SELECT 2" }] });

    // Act
    await render();

    // Assert
    expect(host.querySelector<HTMLButtonElement>("[type=submit]")!.disabled).toBe(true);
  });

  it("starts a new query on the current connection", async () => {
    // Arrange
    useApp.setState({ tabs: [{ id: 1, label: "query_1.sql", sql: "SELECT 2" }] });

    // Act
    await render();

    // Assert
    expect(host.querySelector<HTMLSelectElement>("[name=connection]")!.value).toBe("b");
  });
});
