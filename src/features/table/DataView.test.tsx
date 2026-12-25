// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ tableRows: vi.fn() }));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { DataView } = await import("./DataView");
const { useColumnWidths } = await import("../results/useColumnResize");
const { useTables, emptyTable, tableKey } = await import("./store");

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

describe("DataView", () => {
  it("shows the value of a column added after a row was edited", async () => {
    // Arrange
    api.tableRows.mockResolvedValue({
      columns: ["id", "note"].map((name) => ({ name, dataType: "text", nullable: true, generated: false })),
      primaryKey: ["id"],
      rows: [["1", "fresh"]],
      clipped: [],
      truncated: false,
    });
    const pending = { key: [{ column: "id", value: "1" }], original: { id: "1" }, clipped: [], values: {}, deleted: true };
    useTables.setState({ tables: { [tableKey(table)]: { ...emptyTable, changed: { '["1"]': pending } } } });
    const host = document.createElement("div");

    // Act
    await act(async () => mount(host).render(<DataView table={table} tabs={null} />));

    // Assert
    expect(host.querySelector("tbody")!.textContent).toContain("fresh");
  });
});

describe("DataView cell selection", () => {
  const writeText = vi.fn();
  const data = {
    columns: ["id", "note"].map((name) => ({ name, dataType: "text", nullable: true, generated: false })),
    primaryKey: ["id"],
    rows: [["1", "fresh"]],
    clipped: [] as [number, number][],
    truncated: false,
  };
  const key = [{ column: "id", value: "1" }];
  const pending = { key, original: { id: "1", note: "fresh" }, clipped: [], values: {}, deleted: false };

  async function render(changes: Partial<typeof emptyTable>, loaded = data) {
    writeText.mockReset().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    api.tableRows.mockResolvedValue(loaded);
    useTables.setState({ tables: { [tableKey(table)]: { ...emptyTable, ...changes } } });
    const host = document.body.appendChild(document.createElement("div"));
    await act(async () => mount(host).render(<DataView table={table} tabs={null} />));
    return host;
  }
  const fire = (target: Element, event: Event) => act(async () => void target.dispatchEvent(event));
  const down = (target: Element) => fire(target, new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
  const press = (target: Element, name: string) => fire(target, new KeyboardEvent("keydown", { key: name, ctrlKey: true, bubbles: true, cancelable: true }));
  const grid = (host: Element) => host.querySelector(".data")!;

  it("never copies the change column", async () => {
    // Arrange
    const host = await render({});
    await press(grid(host), "a");

    // Act
    await press(grid(host), "c");

    // Assert
    expect(writeText).toHaveBeenCalledWith("1\tfresh");
  });

  it("selects the row from its change cell", async () => {
    // Arrange
    const host = await render({});
    await down(host.querySelector("tbody td")!);

    // Act
    await press(grid(host), "c");

    // Assert
    expect(writeText).toHaveBeenCalledWith("1\tfresh");
  });

  it("copies the pending value of an edited cell", async () => {
    // Arrange
    const host = await render({ changed: { '["1"]': { ...pending, values: { note: "stale" } } } });
    await down(host.querySelector('[data-cell="0:1"]')!);

    // Act
    await press(grid(host), "c");

    // Assert
    expect(writeText).toHaveBeenCalledWith("stale");
  });

  it("copies the values of a row pending deletion", async () => {
    // Arrange
    const host = await render({ changed: { '["1"]': { ...pending, deleted: true } } });
    await down(host.querySelector('[data-cell="0:1"]')!);

    // Act
    await press(grid(host), "c");

    // Assert
    expect(writeText).toHaveBeenCalledWith("fresh");
  });

  it("copies what was typed in a new row", async () => {
    // Arrange
    const host = await render({ added: [{ id: 1, values: { note: "typed" } }] });
    await down(host.querySelector('[data-cell="1:1"]')!);

    // Act
    await press(grid(host), "c");

    // Assert
    expect(writeText).toHaveBeenCalledWith("typed");
  });

  it("says that a clipped value was copied only in part", async () => {
    // Arrange
    const host = await render({}, { ...data, clipped: [[0, 1]] });
    await down(host.querySelector('[data-cell="0:1"]')!);

    // Act
    await press(grid(host), "c");

    // Assert
    expect(document.querySelector(".selbar span")!.textContent).toBe("Copied 1 cell · 1 value was cut at 10,000 characters");
  });

  it("still edits a selected cell with Enter", async () => {
    // Arrange
    const host = await render({});
    const cell = host.querySelector<HTMLElement>('[data-cell="0:1"]')!;
    await down(cell);

    // Act
    await fire(document.activeElement!, new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));

    // Assert
    expect(host.querySelector<HTMLInputElement>("input.cell-input")!.value).toBe("fresh");
  });

  const header = (host: Element, column: number) => host.querySelectorAll("th")[column];
  const col = (host: Element, column: number) => parseInt(host.querySelectorAll("col")[column]?.style.width);
  const resize = (host: Element, column: number, name: string) =>
    fire(header(host, column), new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true }));

  it("resizes a column of the table editor from its header", async () => {
    // Arrange
    useColumnWidths.setState({}, true);
    const host = await render({});

    // Act
    await resize(host, 1, "ArrowRight");

    // Assert
    expect(col(host, 1)).toBe(56);
  });

  it("fits a table editor column to the widest of its cells", async () => {
    // Arrange
    useColumnWidths.setState({}, true);
    const host = await render({}, { ...data, rows: [["1", "a longer note"]] });
    // jsdom has no layout: a text is 10 px a character. It gives cells 1 px of padding.
    Range.prototype.getBoundingClientRect = function (this: Range) {
      return { width: this.toString().length * 10 } as DOMRect;
    };

    // Act
    await resize(host, 2, "Enter");

    // Assert
    expect(col(host, 2)).toBe(134);
  });
});
