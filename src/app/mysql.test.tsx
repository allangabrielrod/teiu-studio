// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../ipc";

vi.mock("../ipc", () => ({ api: { onFileDrop: () => () => {}, tableRows: () => new Promise(() => {}), listSaved: () => new Promise(() => {}) }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("./store");
const { Rail } = await import("./Chrome");
const { TransferScreen } = await import("../features/transfer/TransferScreen");
const { TableScreen } = await import("../features/table/TableScreen");
const { CommandSearch } = await import("../features/search/CommandSearch");

const table = { connectionId: "m", database: "shop", schema: "shop", name: "orders" };
const tab = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label)!;

const mysql: Profile = { id: "m", name: "shop", engine: "mysql", host: "localhost", port: 3306, database: "shop", user: "u", ssl: "prefer", environment: "development", readOnly: false };

let host: HTMLElement;
let root: Root;
const render = (node: ReactNode) => act(async () => root.render(node));

beforeEach(() => {
  useApp.setState({ connections: [mysql], activeId: mysql.id, connected: { m: true } });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("on a MySQL connection", () => {
  it("disables the query planner", async () => {
    // Act
    await render(<Rail />);

    // Assert
    expect(host.querySelector<HTMLButtonElement>('[aria-label="Query planner"]')!.disabled).toBe(true);
  });

  it("offers no SQL inserts to export", async () => {
    // Act
    await render(<TransferScreen />);

    // Assert
    expect(host.querySelector('option[value="sql"]')).toBeNull();
  });

  it("says that import does not work", async () => {
    // Act
    await render(<TransferScreen />);

    // Assert
    expect(host.textContent).toContain("Import does not work with MySQL yet.");
  });

  it("shows the data of a table", async () => {
    // Arrange
    useApp.setState({ databases: { m: "shop" } });

    // Act
    await render(<TableScreen table={table} />);

    // Assert
    expect(host.querySelector('[aria-label="Filter rows"]')).not.toBeNull();
  });

  it("disables the structure of a table", async () => {
    // Act
    await render(<TableScreen table={table} />);

    // Assert
    expect(tab("Structure").disabled).toBe(true);
  });

  it("opens a searched table in the database that holds it", async () => {
    // Arrange
    const openTable = vi.fn(async () => {});
    useApp.setState({ openTable, completion: { m: [{ schema: "sales", table: "invoices", view: false, columns: [] }] } });
    useApp.setState({ searching: true });
    await render(<CommandSearch />);
    await act(async () => {
      const input = host.querySelector<HTMLInputElement>(".palbox input")!;
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "invoices");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const option = () => [...host.querySelectorAll<HTMLElement>("[role=option]")].find((o) => o.textContent!.includes("invoices"))!;

    // Act
    await act(async () => option().click());

    // Assert
    expect(openTable).toHaveBeenCalledWith({ connectionId: "m", database: "sales", schema: "sales", name: "invoices" });
  });
});
