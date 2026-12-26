// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  tableRows: vi.fn((): Promise<unknown> => new Promise(() => {})),
  tableKeys: vi.fn(() => new Promise(() => {})),
  tableStructure: vi.fn(() => new Promise(() => {})),
  schemaDiagram: vi.fn(() => new Promise(() => {})),
}));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
// jsdom has no layout: the virtualizer needs a size to render rows.
vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 300 });
Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 600 });

const { useApp } = await import("../../app/store");
const { TableScreen } = await import("./TableScreen");

const table = { connectionId: "a", database: "shop_dev", schema: "public", name: "orders" };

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

describe("TableScreen", () => {
  it("shows the structure when its tab is chosen", async () => {
    // Arrange
    useApp.setState({ connected: { a: true }, databases: { a: "shop_dev" } });
    const host = document.createElement("div");
    document.body.append(host);
    await act(async () => mount(host).render(<TableScreen table={table} />));
    const tab = [...host.querySelectorAll("button")].find((b) => b.textContent === "Structure")!;

    // Act
    await act(async () => tab.click());

    // Assert
    expect(api.tableStructure).toHaveBeenCalledOnce();
  });

  it("shows the diagram of the table's schema when its tab is chosen", async () => {
    // Arrange
    useApp.setState({ connected: { a: true }, databases: { a: "shop_dev" } });
    const host = document.createElement("div");
    document.body.append(host);
    await act(async () => mount(host).render(<TableScreen table={table} />));
    const tab = [...host.querySelectorAll("button")].find((b) => b.textContent === "Diagram")!;

    // Act
    await act(async () => tab.click());

    // Assert
    expect(api.schemaDiagram).toHaveBeenCalledWith("a", "shop_dev", "public");
  });
});

describe("a Cassandra table", () => {
  const data = {
    columns: ["id", "name"].map((name) => ({ name, dataType: "text", nullable: true, generated: false })),
    primaryKey: ["id"],
    rows: [["1", "Ana"]],
    clipped: [],
  };
  const profile = { id: "a", name: "a", engine: "cassandra" as const, host: "h", port: 9042, database: "shop_dev", user: "u", ssl: "off" as const, environment: "development" as const, readOnly: false };

  it("lets a value be changed but not the key that names its row", async () => {
    // Arrange
    useApp.setState({ connections: [profile], activeId: "a", connected: { a: true }, databases: { a: "shop_dev" } });
    api.tableRows.mockResolvedValue(data);
    const host = document.createElement("div");
    document.body.append(host);
    const { useTables } = await import("./store");
    useTables.setState({ tables: {} });
    await act(async () => mount(host).render(<TableScreen table={table} />));

    // Act
    const cells = [...host.querySelectorAll("tbody tr td")].slice(1);
    await act(async () => cells.forEach((cell) => cell.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))));

    // Assert
    expect(cells.map((cell) => !!cell.querySelector("input, textarea"))).toEqual([false, true]);
  });
});
