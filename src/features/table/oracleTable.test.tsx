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

const oracle: Profile = { id: "s", name: "shop", engine: "oracle", host: "localhost", port: 1521, database: "shop", user: "u", ssl: "off", environment: "development", readOnly: false };
const statement = 'DELETE FROM "U"."ORDERS" WHERE "ID" = 1;';
const table = { connectionId: "s", database: "shop", schema: "U", name: "orders" };

let host: HTMLElement;
let root: Root;

beforeEach(() => {
  useApp.setState({ connections: [oracle], activeId: "s", connected: { s: true }, databases: { s: "shop" } });
  useTables.setState({ tables: { [tableKey(table)]: { ...emptyTable, review: { statements: [statement], changes: [] } } } });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("a table of an Oracle connection", () => {
  it("has the table editor, structure, diagram and formatter enabled", () => {
    // Act
    const enabled = ["table", "structure", "diagram", "format"].map((screen) => worksWith(engineOf(oracle), screen));

    // Assert
    expect(enabled).toEqual([true, true, true, true]);
  });

  it("shows the review without a BEGIN, which would open a PL/SQL block", async () => {
    // Act
    await act(async () => root.render(<ReviewPanel table={table} />));
    await act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === "SQL")!.click());

    // Assert
    expect([...host.querySelectorAll(".sl")].map((line) => line.textContent)).toEqual([
      statement,
      "COMMIT;",
    ]);
  });
});
