// @vitest-environment jsdom
import { CompletionContext, currentCompletions, startCompletion, type CompletionSource } from "@codemirror/autocomplete";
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

async function suggestions(doc: string) {
  const state = EditorState.create({ doc, extensions: [sqlSupport(tables)] });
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
    useApp.setState({ tabs: [{ id: tab, label: "q.sql", sql: "" }], tabId: tab, selection: "" });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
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
    // Suggestions cannot be accepted the instant they appear.
    await new Promise((resolve) => setTimeout(resolve, 100));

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
    // Suggestions would have appeared within this time.
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(currentCompletions(view.current!.state)).toHaveLength(0);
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
