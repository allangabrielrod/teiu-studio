// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
// jsdom has no layout: the virtualizer needs a size to render rows.
vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 300 });
Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 600 });

const { Grid } = await import("./Grid");
const { useColumnWidths } = await import("./useColumnResize");

const writeText = vi.fn();
const roots: Root[] = [];
let host: HTMLElement;

beforeEach(() => {
  writeText.mockReset().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  host = document.body.appendChild(document.createElement("div"));
  useColumnWidths.setState({}, true);
});
afterEach(() => {
  act(() => roots.splice(0).forEach((root) => root.unmount()));
  document.body.innerHTML = "";
});

const columns = ["id", "note"];
const many = Array.from({ length: 500 }, (_, i) => [String(i), `n${i}`]);

async function render(rows: (string | null)[][], clipped = false) {
  const root = createRoot(host);
  roots.push(root);
  await act(async () => root.render(<Grid columns={columns} rows={rows} clipped={clipped} />));
}

const cell = (row: number, column: number) => host.querySelector(`[data-cell="${row}:${column}"]`)!;
const grid = () => host.querySelector('[role="grid"]')!;
const fire = (target: Element, event: Event) => act(async () => void target.dispatchEvent(event));
const mouse = (target: Element, type: string, init: MouseEventInit = {}) => fire(target, new MouseEvent(type, { bubbles: true, cancelable: true, ...init }));
const press = (key: string, init: KeyboardEventInit = {}) => fire(grid(), new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init }));
const status = () => document.querySelector(".selbar span")?.textContent;
// jsdom's user agent is not a Mac's.
const mod = { ctrlKey: true };

it("selects a block by dragging", async () => {
  // Arrange
  await render(many);
  await mouse(cell(0, 0), "mousedown");

  // Act
  await mouse(cell(2, 1), "mouseover", { buttons: 1 });

  // Assert
  expect(status()).toBe("6 cells selected");
});

it("extends the selection with Shift+click", async () => {
  // Arrange
  await render(many);
  await mouse(cell(0, 0), "mousedown");

  // Act
  await mouse(cell(3, 0), "mousedown", { shiftKey: true });

  // Assert
  expect(status()).toBe("4 cells selected");
});

it("adds a cell with Ctrl+click", async () => {
  // Arrange
  await render(many);
  await mouse(cell(0, 0), "mousedown");

  // Act
  await mouse(cell(3, 1), "mousedown", mod);

  // Assert
  expect(status()).toBe("2 cells selected");
});

it("copies every row of a column, on screen or not, when its header is clicked", async () => {
  // Arrange
  await render(many);
  await mouse(host.querySelectorAll('[role="columnheader"]')[0], "click");

  // Act
  await press("c", mod);

  // Assert
  expect(writeText).toHaveBeenCalledWith(many.map((row) => row[0]).join("\n"));
});

it("selects every cell with Ctrl+A", async () => {
  // Arrange
  await render(many);

  // Act
  await press("a", mod);

  // Assert
  expect(status()).toBe("1000 cells selected");
});

it("extends the selection with Shift and the arrows", async () => {
  // Arrange
  await render(many);
  await mouse(cell(0, 0), "mousedown");

  // Act
  await press("ArrowDown", { shiftKey: true });

  // Assert
  expect(status()).toBe("2 cells selected");
});

it("moves the selected cell with the arrows", async () => {
  // Arrange
  await render(many);
  await mouse(cell(0, 0), "mousedown");

  // Act
  await press("ArrowRight");

  // Assert
  expect(cell(0, 1).getAttribute("aria-selected")).toBe("true");
});

it("clears the selection with Esc", async () => {
  // Arrange
  await render(many);
  await mouse(cell(0, 0), "mousedown");

  // Act
  await press("Escape");

  // Assert
  expect(document.querySelector(".selbar")).toBeNull();
});

it("clears the selection on a click outside the grid", async () => {
  // Arrange
  await render(many);
  await mouse(cell(0, 0), "mousedown");

  // Act
  await mouse(document.body, "mousedown");

  // Assert
  expect(document.querySelector(".selbar")).toBeNull();
});

it("drops the selection when the rows are others", async () => {
  // Arrange
  await render(many);
  await mouse(cell(0, 0), "mousedown");

  // Act
  await act(async () => roots[0].render(<Grid columns={columns} rows={[["9", "z"]]} />));

  // Assert
  expect(document.querySelector(".selbar")).toBeNull();
});

it("selects the row from the context menu", async () => {
  // Arrange
  await render(many);
  await mouse(cell(1, 0), "contextmenu");

  // Act
  await act(async () => [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((b) => b.textContent === "Select row")!.click());

  // Assert
  expect(status()).toBe("2 cells selected");
});

it("says when a copied value had been cut", async () => {
  // Arrange
  await render([["1", `${"x".repeat(10_000)}…`]], true);
  await mouse(cell(0, 1), "mousedown");

  // Act
  await press("c", mod);

  // Assert
  expect(status()).toBe("Copied 1 cell · 1 value was cut at 10,000 characters");
});

it("says when the clipboard refuses the copy", async () => {
  // Arrange
  writeText.mockRejectedValue(new Error("denied"));
  await render(many);
  await mouse(cell(0, 0), "mousedown");

  // Act
  await press("c", mod);

  // Assert
  expect(status()).toBe("Couldn't copy. Press Ctrl C.");
});

const header = (column: number) => host.querySelectorAll<HTMLElement>('[role="columnheader"]')[column];
const widthOf = (column: number) => parseInt(header(column).style.width);
const edge = (column: number) => header(column).querySelector(".rz-r")!;
const drag = async (from: Element, by: number) => {
  await mouse(from, "mousedown", { clientX: 100 });
  await mouse(document.body, "mousemove", { clientX: 100 + by });
  await mouse(document.body, "mouseup", { clientX: 100 + by });
};
const key = (target: Element, name: string) => fire(target, new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true }));

it("widens a column by dragging its right edge", async () => {
  // Arrange
  await render(many);

  // Act
  await drag(edge(0), 50);

  // Assert
  expect(widthOf(0)).toBe(120);
});

it("resizes the column before by dragging a left edge", async () => {
  // Arrange
  await render(many);

  // Act
  await drag(header(1).querySelector(".rz-l")!, 50);

  // Assert
  expect(widthOf(0)).toBe(120);
});

it("keeps a dragged column at least 56 px wide", async () => {
  // Arrange
  await render(many);

  // Act
  await drag(edge(0), -500);

  // Assert
  expect(widthOf(0)).toBe(56);
});

it("does not select the column when a drag ends on its header", async () => {
  // Arrange
  await render(many);
  await mouse(edge(0), "mousedown", { clientX: 100 });

  // Act
  // As the browser does, the click follows the release at once.
  await act(async () => {
    for (const type of ["mouseup", "click"]) header(0).dispatchEvent(new MouseEvent(type, { bubbles: true }));
  });

  // Assert
  expect(document.querySelector(".selbar")).toBeNull();
});

it("fits a column to a value off screen on a double click on its edge", async () => {
  // Arrange
  await render(many.map((row, i) => (i === 400 ? [row[0], "x".repeat(100)] : row)));

  // Act
  await mouse(edge(1), "dblclick");

  // Assert
  expect(widthOf(1)).toBe(806);
});

it("widens the focused header's column with Right", async () => {
  // Arrange
  await render(many);

  // Act
  await key(header(0), "ArrowRight");

  // Assert
  expect(widthOf(0)).toBe(86);
});

it("leaves the selection in place when Right resizes a column", async () => {
  // Arrange
  await render(many);
  await mouse(cell(0, 0), "mousedown");

  // Act
  await key(header(0), "ArrowRight");

  // Assert
  expect(cell(0, 0).getAttribute("aria-selected")).toBe("true");
});

it("fits the focused header's column with Enter", async () => {
  // Arrange
  await render([["1", "x".repeat(100)]]);

  // Act
  await key(header(1), "Enter");

  // Assert
  expect(widthOf(1)).toBe(806);
});

it("selects the focused header's column with Space", async () => {
  // Arrange
  await render(many);

  // Act
  await key(header(0), " ");

  // Assert
  expect(status()).toBe("500 cells selected");
});

it("keeps the widths when the same columns are shown again", async () => {
  // Arrange
  await render(many);
  await drag(edge(0), 50);
  act(() => roots.splice(0).forEach((root) => root.unmount()));

  // Act
  await render([["9", "z".repeat(30)]]);

  // Assert
  expect(widthOf(0)).toBe(120);
});
