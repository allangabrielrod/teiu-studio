// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile, TableData } from "../../ipc";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { ReviewPanel } = await import("./ReviewPanel");
const { rowsOf, setValue, noChanges } = await import("./changes");
const { emptyTable, tableKey, useTables } = await import("./store");

const profile: Profile = { id: "p", name: "shop", engine: "postgres", host: "localhost", port: 5432, database: "shop", user: "u", ssl: "require", environment: "development", readOnly: false };
const table = { connectionId: "p", database: "shop", schema: "public", name: "orders" };
const data: TableData = {
  columns: ["id", "a", "b", "c", "d", "e"].map((name) => ({ name, dataType: "text", nullable: true, generated: false })),
  primaryKey: ["id"],
  rows: [["1", "a", "b", "c", "d", "e"]],
  clipped: [],
  truncated: false,
};
const statements = ["UPDATE \"public\".\"orders\" SET \"e\" = 'two\nlines' WHERE \"id\" = '1';"];

let host: HTMLElement;
let root: Root;

const click = (label: string) =>
  act(async () => [...host.querySelectorAll("button")].find((button) => button.textContent!.includes(label))!.click());
const texts = (selector: string) => [...host.querySelectorAll(selector)].map((node) => node.textContent);

beforeEach(async () => {
  useApp.setState({ connections: [profile], activeId: "p", connected: { p: true }, databases: { p: "shop" } });
  const pending = setValue(noChanges, rowsOf(data)[0], "e", "two\nlines");
  useTables.setState({ tables: { [tableKey(table)]: { ...emptyTable, ...pending, data, review: { statements, changes: [] } } } });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await act(async () => root.render(<ReviewPanel table={table} />));
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("the review of a table's changes", () => {
  it("opens on the diff, leaving out the lines far from a change", () => {
    // Assert
    expect(texts(".glines > *")).toEqual(["⋯ 2 unchanged lines", "33b: 'b'", "44c: 'c'", "55d: 'd'", "6−e: 'e'", "6+e:", "7+  two", "8+  lines"]);
  });

  it("puts the old and the new line beside each other", async () => {
    // Act
    await click("Side by side");

    // Assert
    expect(texts(".gpair")[3]).toBe("6−e: 'e'6+e:");
  });

  it("collapses the lines of a row", async () => {
    // Act
    await click("orders · id 1");

    // Assert
    expect(host.querySelector(".glines")).toBeNull();
  });

  it("shows in the SQL tab exactly the statements Apply runs, in one transaction", async () => {
    // Act
    await click("SQL");

    // Assert
    expect(texts(".sl")).toEqual(["BEGIN;", ...statements, "COMMIT;"]);
  });
});
