// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../../ipc";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { engineOf, worksWith } = await import("../../app/engines");
const { ReviewPanel } = await import("./ReviewPanel");
const { emptyTable, tableKey, useTables } = await import("./store");

const sqlServer: Profile = { id: "s", name: "shop", engine: "sqlserver", host: "localhost", port: 1433, database: "shop", user: "u", ssl: "require", environment: "development", readOnly: false };
const table = { connectionId: "s", database: "shop", schema: "dbo", name: "orders" };

let host: HTMLElement;
let root: Root;

beforeEach(() => {
  useApp.setState({ connections: [sqlServer], activeId: "s", connected: { s: true }, databases: { s: "shop" } });
  useTables.setState({ tables: { [tableKey(table)]: { ...emptyTable, review: { statements: ["DELETE FROM [dbo].[orders] WHERE [id] = 1;"], changes: [] } } } });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("a table of a SQL Server connection", () => {
  it("has the table editor and the structure enabled", () => {
    // Act
    const enabled = ["table", "structure"].map((screen) => worksWith(engineOf(sqlServer), screen));

    // Assert
    expect(enabled).toEqual([true, true]);
  });

  it("shows the review inside a T-SQL transaction", async () => {
    // Act
    await act(async () => root.render(<ReviewPanel table={table} />));
    await act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === "SQL")!.click());

    // Assert
    expect([...host.querySelectorAll(".sl")].map((line) => line.textContent)).toEqual([
      "BEGIN TRANSACTION;",
      "DELETE FROM [dbo].[orders] WHERE [id] = 1;",
      "COMMIT;",
    ]);
  });
});
