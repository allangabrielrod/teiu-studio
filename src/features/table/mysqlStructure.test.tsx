// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../../ipc";

const api = vi.hoisted(() => ({
  tableRows: vi.fn(() => new Promise(() => {})),
  tableStructure: vi.fn(() => new Promise(() => {})),
  treeChildren: vi.fn(async () => [
    { label: "orders", icon: "table", dir: false, expandable: true, node: { kind: "table", database: "shop", schema: "shop", name: "orders" } },
  ]),
}));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { TableScreen } = await import("./TableScreen");
const { ObjectTree } = await import("../tree/ObjectTree");

const mysql: Profile = { id: "m", name: "shop", engine: "mysql", host: "localhost", port: 3306, database: "shop", user: "u", ssl: "off", environment: "development", readOnly: false };
const table = { connectionId: "m", database: "shop", schema: "shop", name: "orders" };

let host: HTMLElement;
let root: Root;
const render = (node: React.ReactNode) => act(async () => root.render(node));
const button = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!;

beforeEach(() => {
  api.tableRows.mockClear();
  api.tableStructure.mockClear();
  useApp.setState({ connections: [mysql], activeId: "m", connected: { m: true }, databases: { m: "shop" } });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("a table of a MySQL connection", () => {
  it("opens on its structure", async () => {
    // Act
    await render(<TableScreen table={table} />);

    // Assert
    expect([api.tableStructure.mock.calls.length, api.tableRows.mock.calls.length]).toEqual([1, 0]);
  });

  it("keeps the data view disabled", async () => {
    // Act
    await render(<TableScreen table={table} />);

    // Assert
    expect(button("Data").disabled).toBe(true);
  });

  it("is opened from the tree", async () => {
    // Arrange
    const openTable = vi.fn(async () => {});
    useApp.setState({ openTable });
    await render(<ObjectTree />);
    const node = host.querySelector<HTMLButtonElement>('button.label[title="orders"]')!;

    // Act
    await act(async () => node.click());

    // Assert
    expect(openTable).toHaveBeenCalledWith(table);
  });
});
