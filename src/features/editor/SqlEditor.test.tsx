// @vitest-environment jsdom
import { CompletionContext, currentCompletions, startCompletion, type CompletionSource, completionStatus } from "@codemirror/autocomplete";
import { undo } from "@codemirror/commands";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { act, createRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => ({ kind: "other", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
// jsdom lays nothing out.
Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect = () => new DOMRect();

const { useApp } = await import("../../app/store");
const { SqlEditor, sqlSupport } = await import("./SqlEditor");
const { defaults, usePreferences } = await import("../settings/preferences");

const tables = [{ schema: "public", table: "orders", view: false, columns: [{ name: "total", dataType: "numeric(10,2)" }, { name: "createdAt", dataType: "date" }] }];

async function suggestions(doc: string, support = sqlSupport(tables)) {
  const state = EditorState.create({ doc, extensions: [support] });
  const sources = state.languageDataAt<CompletionSource>("autocomplete", doc.length);
  const results = await Promise.all(sources.map((source) => source(new CompletionContext(state, doc.length, true))));
  return results.flatMap((result) => result?.options ?? []);
}

describe("column suggestions", () => {
  it("show the column's type", async () => {
    // Act
    const options = await suggestions("select orders.");

    // Assert
    expect(options.find((o) => o.label === "total")?.detail).toBe("numeric(10,2)");
  });

  it("quote a name that PostgreSQL would fold to lowercase", async () => {
    // Act
    const options = await suggestions("select orders.");

    // Assert
    expect(options.find((o) => o.label === "createdAt")?.apply).toBe('"createdAt"');
  });
});

describe("Oracle suggestions", () => {
  const orders = [{ schema: "SHOP", table: "ORDERS", view: false, columns: [{ name: "TOTAL", dataType: "NUMBER" }, { name: "createdAt", dataType: "DATE" }] }];
  const columns = () => suggestions("select ORDERS.", sqlSupport(orders, "en-US", "oracle", "shop"));

  it("leave an upper case name of the user's schema unquoted", async () => {
    // Act
    const options = await columns();

    // Assert
    expect(options.find((o) => o.label === "TOTAL")?.apply).toBeUndefined();
  });

  it("quote a name that Oracle would fold to upper case", async () => {
    // Act
    const options = await columns();

    // Assert
    expect(options.find((o) => o.label === "createdAt")?.apply).toBe('"createdAt"');
  });
});

describe("name suggestions", () => {
  const relation = (schema: string, table: string, view = false) => ({ schema, table, view, columns: [{ name: "id", dataType: "integer" }] });
  const detailOf = async (label: string, support: ReturnType<typeof sqlSupport>, doc = "select ") =>
    (await suggestions(doc, support)).find((o) => o.label === label)?.detail;

  it("mark a table as a table", async () => {
    // Act
    const detail = await detailOf("orders", sqlSupport(tables));

    // Assert
    expect(detail).toBe("Table");
  });

  it("mark a view as a view", async () => {
    // Arrange
    const support = sqlSupport([relation("public", "paid_orders", true)]);

    // Act
    const detail = await detailOf("paid_orders", support);

    // Assert
    expect(detail).toBe("View");
  });

  it("mark a schema as a schema", async () => {
    // Arrange
    const support = sqlSupport([relation("audit", "events")]);

    // Act
    const detail = await detailOf("audit", support);

    // Assert
    expect(detail).toBe("Schema");
  });

  it("mark the default schema as a schema when it has no tables", async () => {
    // Arrange
    const support = sqlSupport([]);

    // Act
    const detail = await detailOf("public", support);

    // Assert
    expect(detail).toBe("Schema");
  });

  it("mark a table of another schema after its schema's name", async () => {
    // Arrange
    const support = sqlSupport([relation("audit", "events")]);

    // Act
    const detail = await detailOf("events", support, "select audit.");

    // Assert
    expect(detail).toBe("Table");
  });

  it("keep a dot inside a table's name", async () => {
    // Arrange
    const support = sqlSupport([relation("public", "orders.old")]);

    // Act
    const options = await suggestions("select ", support);

    // Assert
    expect(options.find((o) => o.label === "orders.old")?.apply).toBe('"orders.old"');
  });

  it("quote a table name that PostgreSQL would fold to lowercase", async () => {
    // Arrange
    const support = sqlSupport([relation("public", "OrderItems")]);

    // Act
    const options = await suggestions("select ", support);

    // Assert
    expect(options.find((o) => o.label === "OrderItems")?.apply).toBe('"OrderItems"');
  });

  it("mark a keyword as a keyword", async () => {
    // Act
    const detail = await detailOf("SELECT", sqlSupport(tables), "sel");

    // Assert
    expect(detail).toBe("Keyword");
  });

  it("describe the type in the interface's language", async () => {
    // Act
    const detail = await detailOf("orders", sqlSupport(tables, "pt-BR"));

    // Assert
    expect(detail).toBe("Tabela");
  });
});

describe("MySQL name suggestions", () => {
  const support = (table: string) => sqlSupport([{ schema: "shop", table, view: false, columns: [] }], "en-US", "mysql", "shop");

  it("quote a name with backquotes", async () => {
    // Arrange
    const orders = support("order items");

    // Act
    const options = await suggestions("select ", orders);

    // Assert
    expect(options.find((o) => o.label === "order items")?.apply).toBe("`order items`");
  });

  it("leave the case of a name alone", async () => {
    // Arrange
    const orders = support("OrderItems");

    // Act
    const options = await suggestions("select ", orders);

    // Assert
    expect(options.find((o) => o.label === "OrderItems")?.apply).toBeUndefined();
  });

  it("suggest no public schema", async () => {
    // Arrange
    const orders = support("orders");

    // Act
    const options = await suggestions("select ", orders);

    // Assert
    expect(options.map((o) => o.label)).not.toContain("public");
  });
});

describe("SqlEditor", () => {
  const view = createRef<EditorView>() as React.RefObject<EditorView | null>;
  let host: HTMLElement;
  let root: Root;
  let tab = 100;
  const show = () => act(async () => root.render(<SqlEditor tables={tables} viewRef={view} />));
  const leave = () => act(async () => root.render(<></>));
  const type = (text: string) =>
    act(async () => view.current!.dispatch({ changes: { from: 0, insert: text }, selection: { anchor: text.length }, userEvent: "input.type" }));

  beforeEach(() => {
    tab += 1;
    usePreferences.setState({ values: defaults });
    useApp.setState({ tabs: [{ id: tab, label: "q.sql", sql: "" }], tabId: tab, selection: "", language: "en-US" });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    vi.useRealTimers();
    act(() => root.unmount());
    host.remove();
  });

  it("keeps the undo history after leaving the screen", async () => {
    // Arrange
    await show();
    await type("select 1");
    await leave();
    await show();

    // Act
    await act(async () => void undo(view.current!));

    // Assert
    expect(view.current!.state.doc.toString()).toBe("");
  });

  it("keeps the selection after leaving the screen", async () => {
    // Arrange
    await show();
    await type("select 1");
    await act(async () => view.current!.dispatch({ selection: { anchor: 0, head: 6 } }));
    await leave();

    // Act
    await show();

    // Assert
    expect(useApp.getState().selection).toBe("select");
  });

  it("inserts the highlighted suggestion with Tab", async () => {
    // Arrange
    await show();
    await type("select orders.tot");
    startCompletion(view.current!);
    await vi.waitFor(() => expect(currentCompletions(view.current!.state)).not.toHaveLength(0));
    // Suggestions cannot be accepted the instant they appear, so move the clock on.
    vi.setSystemTime(Date.now() + 1000);

    // Act
    await act(async () => void view.current!.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", code: "Tab", keyCode: 9, bubbles: true })));

    // Assert
    expect(view.current!.state.doc.toString()).toBe("select orders.total");
  });

  it("applies a changed preference to a tab opened before", async () => {
    // Arrange
    await show();
    await leave();
    usePreferences.getState().set("tabWidth", 4);

    // Act
    await show();

    // Assert
    expect(view.current!.state.tabSize).toBe(4);
  });

  it("describes suggestions in a language chosen after it was opened", async () => {
    // Arrange
    await show();
    await act(async () => useApp.getState().setLanguage("pt-BR"));
    await type("select ord");

    // Act
    startCompletion(view.current!);

    // Assert
    await vi.waitFor(() => expect(currentCompletions(view.current!.state).find((o) => o.label === "orders")?.detail).toBe("Tabela"));
  });

  it("suggests while typing when autocomplete is on", async () => {
    // Arrange
    await show();

    // Act
    await type("select orders.tot");

    // Assert
    await vi.waitFor(() => expect(currentCompletions(view.current!.state)).not.toHaveLength(0));
  });

  it("does not suggest while typing when autocomplete is off", async () => {
    // Arrange
    usePreferences.getState().set("autocomplete", false);
    await show();

    // Act
    await type("select orders.tot");

    // Assert
    // Typing starts a completion at once, or never.
    expect(completionStatus(view.current!.state)).toBeNull();
  });

  it("still suggests on request when autocomplete is off", async () => {
    // Arrange
    usePreferences.getState().set("autocomplete", false);
    await show();
    await type("select orders.tot");

    // Act
    startCompletion(view.current!);

    // Assert
    await vi.waitFor(() => expect(currentCompletions(view.current!.state)).not.toHaveLength(0));
  });
});
