// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SchemaDiagram } from "../../ipc";

const api = vi.hoisted(() => ({ schemaDiagram: vi.fn(), exportDiagram: vi.fn() }));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
const toPng = vi.hoisted(() => vi.fn());
vi.mock("./png", () => ({ toPng, themeColors: () => ({}) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
// jsdom refuses to capture a pointer it did not create.
Element.prototype.setPointerCapture = () => {};

const { useApp } = await import("../../app/store");
const { Diagram } = await import("./Diagram");

const diagram: SchemaDiagram = {
  tables: [
    { name: "customers", columns: [{ name: "id", dataType: "bigint", primary: true, foreign: false }] },
    { name: "orders", columns: [{ name: "customer_id", dataType: "bigint", primary: false, foreign: true }] },
  ],
  relations: [{ table: "orders", columns: ["customer_id"], target: "customers", targetColumns: ["id"] }],
};

let host: HTMLElement;
let root: Root;
const render = () =>
  act(async () => root.render(<Diagram connectionId="a" database="shop_dev" schema="public" lead={null} />));
const button = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!;
const click = (name: string) => act(async () => button(name).click());
const box = () => host.querySelector<HTMLElement>(".er-box")!;
const pointer = (type: string, x: number) =>
  act(async () => void box().dispatchEvent(new MouseEvent(type, { bubbles: true, clientX: x, clientY: 0 })));
const drag = async () => {
  await pointer("pointerdown", 0);
  await pointer("pointermove", 50);
  await pointer("pointerup", 50);
};

describe("Diagram", () => {
  beforeEach(() => {
    api.schemaDiagram.mockReset().mockResolvedValue(diagram);
    api.exportDiagram.mockReset().mockResolvedValue("/tmp/shop.png");
    toPng.mockReset().mockResolvedValue(new Uint8Array([1]));
    useApp.setState({ toast: "", treeVersion: {} });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("shows a box for each table", async () => {
    // Act
    await render();

    // Assert
    expect([...host.querySelectorAll(".er-name")].map((e) => e.textContent)).toEqual(["customers", "orders"]);
  });

  it("draws a line for each foreign key", async () => {
    // Act
    await render();

    // Assert
    expect(host.querySelectorAll(".er-lines path")).toHaveLength(1);
  });

  it("describes the relationships for screen readers", async () => {
    // Act
    await render();

    // Assert
    expect(host.querySelector('[role="img"]')!.getAttribute("aria-label")).toBe(
      "Entity diagram of shop_dev · public: 2 tables. orders (customer_id) references customers (id)",
    );
  });

  it("moves a dragged table", async () => {
    // Arrange
    await render();
    const before = parseFloat(box().style.left);

    // Act
    await drag();

    // Assert
    expect(parseFloat(box().style.left)).toBe(before + 50);
  });

  it("puts a dragged table back with Auto arrange", async () => {
    // Arrange
    await render();
    const before = box().style.left;
    await drag();

    // Act
    await click("Auto arrange");

    // Assert
    expect(box().style.left).toBe(before);
  });

  it("sends the picture to be saved under the database and schema", async () => {
    // Arrange
    await render();

    // Act
    await click("Export PNG");

    // Assert
    expect(api.exportDiagram).toHaveBeenCalledWith("shop_dev-public", new Uint8Array([1]));
  });

  it("says where the picture was saved", async () => {
    // Arrange
    await render();

    // Act
    await click("Export PNG");

    // Assert
    expect(useApp.getState().toast).toBe("Diagram saved to /tmp/shop.png");
  });

  it("says nothing when the save dialog is dismissed", async () => {
    // Arrange
    api.exportDiagram.mockResolvedValue(null);
    await render();

    // Act
    await click("Export PNG");

    // Assert
    expect(useApp.getState().toast).toBe("");
  });

  it("says when the schema has no tables", async () => {
    // Arrange
    api.schemaDiagram.mockResolvedValue({ tables: [], relations: [] });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("No tables in this schema");
  });

  it("shows why the schema could not be read", async () => {
    // Arrange
    api.schemaDiagram.mockRejectedValue("denied");

    // Act
    await render();

    // Assert
    expect(host.querySelector('[role="alert"]')!.textContent).toBe("denied");
  });
});
