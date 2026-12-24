// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  tableRows: vi.fn(() => new Promise(() => {})),
  tableStructure: vi.fn(() => new Promise(() => {})),
  schemaDiagram: vi.fn(() => new Promise(() => {})),
}));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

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
