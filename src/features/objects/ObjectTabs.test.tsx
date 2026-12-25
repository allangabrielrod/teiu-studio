// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { NodeRef, Profile } from "../../ipc";

const api = vi.hoisted(() => {
  const at = { database: "d", schema: "public" };
  const node = (label: string, kind: string, extra = {}) => ({
    label, icon: kind, dir: false, expandable: kind === "table", node: { ...at, kind, name: label, ...extra },
  });
  return {
    connect: vi.fn(async () => {}),
    completion: vi.fn(async () => []),
    treeChildren: vi.fn(async (_: string, parent: NodeRef) => {
      if (parent.kind === "server") return [{ label: "Tables", icon: "table", dir: true, expandable: true, node: { ...at, kind: "tables" } }];
      if (parent.kind === "tables") return [node("orders", "table"), node("customers", "table")];
      if (parent.kind === "table") return [{ label: "Columns", icon: "column", dir: true, expandable: true, node: { ...at, kind: "columns", name: parent.name } }];
      return [{ label: "total : numeric", icon: "column", dir: false, expandable: false, node: { ...at, kind: "leaf", name: "total : numeric" } }];
    }),
    dropObject: vi.fn(async (_: string, __: NodeRef, confirmed: string | null) =>
      confirmed ? { status: "done" } : { status: "needsConfirmation", statement: 'DROP TABLE public.orders;' },
    ),
  };
});
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useTreeMemory } = await import("../tree/memory");
const { ObjectTree } = await import("../tree/ObjectTree");
const { DropDialog } = await import("./DropDialog");
const { useObjects } = await import("./store");
const { queryFor } = await import("./actions");

const profile: Profile = {
  id: "a", name: "a", host: "h", port: 1, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false,
};

let root: Root;
let host: HTMLElement;

const click = (selector: string) => act(async () => host.querySelector<HTMLButtonElement>(selector)!.click());
const label = (name: string) => click(`.label[title="${name}"]`);
const twisty = (name: string) => click(`.tw[aria-label="${name}"]`);
const menuItem = (name: string) =>
  act(async () => [...host.querySelectorAll<HTMLButtonElement>('[role="menuitem"], .dlg button')].find((b) => b.textContent === name)!.click());
const shownLabels = () => [...host.querySelectorAll(".node .label .nm")].map((n) => n.textContent);
const filter = (text: string) =>
  act(async () => {
    const input = host.querySelector<HTMLInputElement>('input[type="search"]')!;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, text);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });

describe("object browser", () => {
  beforeEach(async () => {
    vi.clearAllMocks();
    useTreeMemory.setState({ open: {} });
    useObjects.setState({ tabs: [], activeId: null, dropping: null });
    useApp.setState({ connections: [profile], activeId: "a", connected: { a: true }, treeVersion: {} });
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
    await act(async () => root.render(<><ObjectTree /><DropDialog /></>));
    await twisty("Tables");
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("opens a clicked table in a tab", async () => {
    // Act
    await label("orders");

    // Assert
    expect(useObjects.getState().tabs.map((t) => [t.name, t.view])).toEqual([["orders", "data"]]);
  });

  it("selects the tab of an object that is already open", async () => {
    // Arrange
    await label("orders");
    await label("customers");

    // Act
    await label("orders");

    // Assert
    expect(useObjects.getState().tabs).toHaveLength(2);
    expect(useObjects.getState().tabs[0].id).toBe(useObjects.getState().activeId);
  });

  it("opens the table of a clicked column on Columns", async () => {
    // Arrange
    await twisty("orders");
    await twisty("Columns");

    // Act
    await label("total : numeric");

    // Assert
    expect(useObjects.getState().tabs.map((t) => [t.name, t.view])).toEqual([["orders", "columns"]]);
  });

  it("goes back to the query tabs when one is picked", async () => {
    // Arrange
    await label("orders");

    // Act
    await act(async () => useApp.getState().pickTab(useApp.getState().tabId));

    // Assert
    expect(useObjects.getState().activeId).toBeNull();
  });

  it("shows only the matches and the nodes above them when filtered", async () => {
    // Act
    await filter("ord");

    // Assert
    expect(shownLabels()).toEqual(["a", "Tables", "orders"]);
  });

  it("opens the object menu on right click", async () => {
    // Act
    await act(async () => void host.querySelector('.label[title="orders"]')!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true })));

    // Assert
    expect([...host.querySelectorAll('[role="menuitem"]')].map((b) => b.textContent)).toEqual([
      "View data", "View columns", "View definition", "New query", "Copy name", "Export SQL dump…", "Drop…",
    ]);
  });

  it("keeps the object tab on screen while asking to drop it", async () => {
    // Arrange
    await label("orders");
    await click('.more[aria-label="Options for orders"]');

    // Act
    await menuItem("Drop…");

    // Assert
    expect(useObjects.getState().activeId).not.toBeNull();
  });

  it("shows the statement before dropping anything", async () => {
    // Arrange
    await click('.more[aria-label="Options for orders"]');

    // Act
    await menuItem("Drop…");

    // Assert
    expect(host.querySelector(".sql-box")!.textContent).toBe("DROP TABLE public.orders;");
    expect(api.dropObject).toHaveBeenCalledTimes(1);
  });

  it("drops with the statement that was confirmed", async () => {
    // Arrange
    await click('.more[aria-label="Options for orders"]');
    await menuItem("Drop…");

    // Act
    await menuItem("Drop");

    // Assert
    expect(api.dropObject).toHaveBeenLastCalledWith("a", expect.objectContaining({ name: "orders" }), "DROP TABLE public.orders;");
  });

  it("drops nothing when the confirmation is cancelled", async () => {
    // Arrange
    await click('.more[aria-label="Options for orders"]');
    await menuItem("Drop…");

    // Act
    await menuItem("Cancel");

    // Assert
    expect(api.dropObject).toHaveBeenCalledTimes(1);
  });
});

describe("queryFor", () => {
  const object = { connectionId: "a", database: "d", schema: "public" };

  it("quotes the names of a relation", () => {
    // Act
    const sql = queryFor({ ...object, kind: "table", name: 'Odd "name' });

    // Assert
    expect(sql).toBe('SELECT * FROM "public"."Odd ""name" LIMIT 100;');
  });

  it("leaves a function's argument types as a comment", () => {
    // Act
    const sql = queryFor({ ...object, kind: "function", name: "total(bigint)" });

    // Assert
    expect(sql).toBe('SELECT * FROM "public"."total"(/* bigint */);');
  });
});
