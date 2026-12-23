// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ tableRows: vi.fn() }));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { DataView } = await import("./DataView");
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
