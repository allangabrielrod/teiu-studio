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

const writeText = vi.fn();
const roots: Root[] = [];
let host: HTMLElement;

beforeEach(() => {
  writeText.mockReset().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  host = document.body.appendChild(document.createElement("div"));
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
