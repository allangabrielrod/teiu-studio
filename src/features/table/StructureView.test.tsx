// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile, TableStructure } from "../../ipc";

const api = vi.hoisted(() => ({
  tableStructure: vi.fn(),
  previewAddColumn: vi.fn(),
  addColumn: vi.fn(),
  completion: vi.fn(async () => []),
}));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { StructureView } = await import("./StructureView");

const table = { connectionId: "a", database: "shop_dev", schema: "public", name: "orders" };
const structure: TableStructure = {
  columns: [
    { name: "customer_id", dataType: "bigint", nullable: false, default: null, primary: false, unique: false, references: ["customers.id"] },
  ],
  indexes: [{ name: "orders_customer_idx", columns: ["customer_id"], unique: false }],
};
const profile: Profile = {
  id: "a", name: "shop", host: "h", port: 1, database: "shop_dev", user: "u", ssl: "off", environment: "development", readOnly: false,
};

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<StructureView table={table} tabs={null} />));
const button = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!;
const click = (name: string) => act(async () => button(name).click());
const type = (label: string, value: string) =>
  act(async () => {
    const input = host.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
const review = async () => {
  await click("Add column");
  await type("Name", "note");
  await type("type", "text");
  await click("Review SQL");
};

describe("StructureView", () => {
  beforeEach(() => {
    api.tableStructure.mockReset().mockResolvedValue(structure);
    api.previewAddColumn.mockReset().mockResolvedValue("ALTER TABLE shown");
    api.addColumn.mockReset().mockResolvedValue(undefined);
    useApp.setState({ connections: [profile], activeId: "a", writable: {}, connected: { a: true } });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("shows the target of a foreign key", async () => {
    // Act
    await render();

    // Assert
    expect(host.querySelector("tbody")!.textContent).toContain("→ customers.id");
  });

  it("lists the indexes", async () => {
    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("orders_customer_idx");
  });

  it("shows the SQL before running it", async () => {
    // Arrange
    await render();

    // Act
    await review();

    // Assert
    expect([host.querySelector("pre")?.textContent, api.addColumn.mock.calls.length]).toEqual(["ALTER TABLE shown", 0]);
  });

  it("adds the reviewed column when applied", async () => {
    // Arrange
    await render();
    await review();

    // Act
    await click("Apply to shop_dev");

    // Assert
    expect(api.addColumn).toHaveBeenCalledWith(
      "a",
      { database: "shop_dev", schema: "public", name: "orders" },
      { name: "note", dataType: "text", nullable: true, default: null },
    );
  });

  it("drops the shown SQL when the form changes", async () => {
    // Arrange
    await render();
    await review();

    // Act
    await type("Name", "other");

    // Assert
    expect(host.querySelector("pre")).toBeNull();
  });

  it("announces a history change when the server refuses the column", async () => {
    // Arrange
    api.addColumn.mockRejectedValue("denied");
    useApp.setState({ historyVersion: 0 });
    await render();
    await review();

    // Act
    await click("Apply to shop_dev");

    // Assert
    expect(useApp.getState().historyVersion).toBe(1);
  });

  it("reloads the structure once the column is added", async () => {
    // Arrange
    await render();
    await review();

    // Act
    await click("Apply to shop_dev");

    // Assert
    expect(api.tableStructure).toHaveBeenCalledTimes(2);
  });

  it("shows the error when the server refuses the column", async () => {
    // Arrange
    api.addColumn.mockRejectedValue("denied");
    await render();
    await review();

    // Act
    await click("Apply to shop_dev");

    // Assert
    expect(host.querySelector("[role=alert]")?.textContent).toBe("denied");
  });

  it("keeps the form when the server refuses the column", async () => {
    // Arrange
    api.addColumn.mockRejectedValue("denied");
    await render();
    await review();

    // Act
    await click("Apply to shop_dev");

    // Assert
    expect(host.textContent).toContain("Apply to shop_dev");
  });

  it("does not offer a new column on a read-only connection", async () => {
    // Arrange
    useApp.setState({ connections: [{ ...profile, readOnly: true }] });

    // Act
    await render();

    // Assert
    expect(button("Add column").disabled).toBe(true);
  });

  it("does not apply in production until writing is enabled", async () => {
    // Arrange
    useApp.setState({ connections: [{ ...profile, environment: "production" }] });
    await render();

    // Act
    await review();

    // Assert
    expect(button("Apply to shop_dev").disabled).toBe(true);
  });
});
