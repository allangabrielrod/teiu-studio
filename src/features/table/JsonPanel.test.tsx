// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ tableRows: vi.fn(), applyChanges: vi.fn() }));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
// jsdom has no layout: the virtualizer needs a size to render rows.
vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 300 });
Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 600 });

const { DataView } = await import("./DataView");
const { useTables, tableKey } = await import("./store");
const { useApp } = await import("../../app/store");

const table = { connectionId: "a", database: "shop_dev", schema: "public", name: "orders" };
const stored = '{"big": 12345678901234567890, "city": "Recife"}';

const roots: Root[] = [];
afterEach(() => {
  act(() => roots.splice(0).forEach((root) => root.unmount()));
  document.body.innerHTML = "";
  useTables.setState({ tables: {} });
});

/** The table editor with one row, and the panel of its JSON value open. */
async function open(value: string | null = stored, { readOnly = false, clipped = false } = {}) {
  api.tableRows.mockResolvedValue({
    columns: [["id", "integer"], ["metadata", "jsonb"]].map(([name, dataType]) => ({ name, dataType, nullable: true, generated: false })),
    primaryKey: ["id"],
    rows: [["1", value]],
    clipped: clipped ? [[0, 1]] : [],
  });
  useApp.setState({ connections: [{ id: "a", engine: "postgres", readOnly } as never], activeId: "a" });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  roots.push(root);
  await act(async () => root.render(<DataView table={table} tabs={null} />));
  await act(async () => host.querySelector<HTMLButtonElement>(".jcell")!.click());
  return host;
}

const button = (host: Element, text: string) => [...host.querySelectorAll<HTMLButtonElement>(".jdrawer button")].find((b) => b.textContent === text)!;
const click = (element: HTMLElement) => act(async () => element.click());
/** React follows the value through the native setter. */
const type = (field: HTMLInputElement | HTMLTextAreaElement, text: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")!.set!.call(field, text);
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
const press = (element: Element, key: string) => act(async () => void element.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true })));
const pending = () => Object.values(useTables.getState().tables[tableKey(table)].changed)[0]?.values;

describe("JSON panel", () => {
  it("adds the edit to the pending changes without rewriting other values", async () => {
    // Arrange
    const host = await open();
    await click(host.querySelector<HTMLButtonElement>(".jval.str")!);
    const field = host.querySelector<HTMLInputElement>(".jin")!;
    await type(field, "Fortaleza");
    await press(field, "Enter");

    // Act
    await click(button(host, "Save change"));

    // Assert
    expect(pending()).toEqual({ metadata: '{"big":12345678901234567890,"city":"Fortaleza"}' });
  });

  it("writes nothing to the database when a change is kept", async () => {
    // Arrange
    const host = await open();
    await click(button(host, "Text"));
    await type(host.querySelector("textarea")!, "[]");

    // Act
    await click(button(host, "Save change"));

    // Assert
    expect(api.applyChanges).not.toHaveBeenCalled();
  });

  it("changes nothing when the value is saved as it was", async () => {
    // Arrange
    const host = await open();

    // Act
    await click(button(host, "Save change"));

    // Assert
    expect(pending()).toBeUndefined();
  });

  it("undoes a tree edit with Esc", async () => {
    // Arrange
    const host = await open();
    await click(host.querySelector<HTMLButtonElement>(".jval.str")!);
    const field = host.querySelector<HTMLInputElement>(".jin")!;
    await type(field, "Fortaleza");

    // Act
    await press(field, "Escape");

    // Assert
    expect(host.querySelector(".jval.str")!.textContent).toBe('"Recife"');
  });

  it("says why the text is not JSON", async () => {
    // Arrange
    const host = await open();
    await click(button(host, "Text"));

    // Act
    await type(host.querySelector("textarea")!, "{");

    // Assert
    expect(host.querySelector(".jerr")!.textContent).toContain("Invalid JSON");
  });

  it.each(["Tree", "Format", "Save change"])("disables %s while the text is not JSON", async (name) => {
    // Arrange
    const host = await open();
    await click(button(host, "Text"));

    // Act
    await type(host.querySelector("textarea")!, "{");

    // Assert
    expect(button(host, name).disabled).toBe(true);
  });

  it("sets SQL NULL apart from the JSON null", async () => {
    // Arrange
    const host = await open();
    await click(button(host, "Set to NULL"));

    // Act
    await click(button(host, "Save change"));

    // Assert
    expect(pending()).toEqual({ metadata: null });
  });

  it("keeps a typed null as a JSON document", async () => {
    // Arrange
    const host = await open(null);
    await type(host.querySelector("textarea")!, "null");

    // Act
    await click(button(host, "Save change"));

    // Assert
    expect(pending()).toEqual({ metadata: "null" });
  });

  it("only shows the value on a read-only connection", async () => {
    // Act
    const host = await open(stored, { readOnly: true });

    // Assert
    expect(button(host, "Save change")).toBeUndefined();
  });

  it("does not edit a value that arrived cut", async () => {
    // Act
    const host = await open('{"a": "…', { clipped: true });

    // Assert
    expect(host.querySelector("textarea")!.readOnly).toBe(true);
  });

  it("selects the cell when its value is pressed", async () => {
    // Arrange
    const host = await open();
    const value = host.querySelector<HTMLButtonElement>(".jcell")!;

    // Act
    await act(async () => void value.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 })));

    // Assert
    expect(value.closest("td")!.getAttribute("aria-selected")).toBe("true");
  });
});
