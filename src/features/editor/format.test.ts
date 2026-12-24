import { history, undo } from "@codemirror/commands";
import { EditorState, type Transaction, type TransactionSpec } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { defaults, usePreferences } from "../settings/preferences";
import { formatChange, formatEditor, formatKey, formatSql } from "./format";

const editor = (doc: string, anchor = 0, head = anchor) =>
  EditorState.create({ doc, selection: { anchor, head }, extensions: [history()] });

const format = (state: EditorState) => state.update(formatChange(state)!).state;

describe("formatSql", () => {
  it("lays out a query with uppercase keywords", () => {
    // Act
    const result = formatSql("select id,name from users where id=1");

    // Assert
    expect(result).toBe("SELECT\n  id,\n  name\nFROM\n  users\nWHERE\n  id = 1");
  });

  it("keeps the keyword case when uppercasing is off", () => {
    // Act
    const result = formatSql("select 1", { uppercase: false });

    // Assert
    expect(result).toBe("select\n  1");
  });

  it("indents with the given width", () => {
    // Act
    const result = formatSql("select 1", { tabWidth: 4 });

    // Assert
    expect(result).toBe("SELECT\n    1");
  });

  it("formats arithmetic with a modulo", () => {
    // Act
    const result = formatSql("select a%2");

    // Assert
    expect(result).toBe("SELECT\n  a % 2");
  });

  it.each([
    ["line comment", "select 1 -- From  here\nfrom t", "-- From  here\n"],
    ["multi-line block comment", "select 1\n    /* from\n         where */\nfrom t", "/* from\n         where */"],
    ["nested block comment", "select /* a /* b */ select */ 1", "/* a /* b */ select */"],
    ["string", "select 'from  a\n   where'", "'from  a\n   where'"],
    ["escape string", "select E'it\\'s  from'", "E'it\\'s  from'"],
    ["quoted name", 'select "Select  From" from t', '"Select  From"'],
    ["dollar-quoted body", "create function f() returns int as $body$\nbegin   return 1; end\n$body$ language plpgsql", "$body$\nbegin   return 1; end\n$body$"],
    ["multi-character operator", "select data->>'a' from t where tags@>'{x}'", "tags @> '{x}'"],
  ])("leaves a %s intact", (_name, script, kept) => {
    // Act
    const result = formatSql(script);

    // Assert
    expect(result).toContain(kept);
  });

  it.each([
    ["an unterminated string", "select 'a from t"],
    ["an unterminated block comment", "select 1 /* from t"],
    ["an unterminated dollar quote", "do $$ begin select 1"],
    ["unbalanced parentheses", "select (( from t"],
    ["a psql command", "\\d users"],
    ["a number glued to a name", "select 1from t"],
    ["strings continued on the next line", "select 'a'\n'b'"],
  ])("refuses %s", (_name, script) => {
    // Act
    const result = formatSql(script);

    // Assert
    expect(result).toBeNull();
  });
});

describe("formatChange", () => {
  it("formats only the selection", () => {
    // Arrange
    const state = editor("select 1;\nselect 2;", 10, 19);

    // Act
    const result = format(state);

    // Assert
    expect(result.doc.toString()).toBe("select 1;\nSELECT\n  2;");
  });

  it("is undone in one step, apart from the typing before it", () => {
    // Arrange
    const typed = editor("").update({ changes: { from: 0, insert: "select a,b from t" }, userEvent: "input.type" }).state;
    let state = format(typed);

    // Act
    undo({ state, dispatch: (tr: Transaction) => (state = tr.state) });

    // Assert
    expect(state.doc.toString()).toBe("select a,b from t");
  });

  it("does nothing when the selection starts inside a string", () => {
    // Arrange
    const state = editor("select 'a from b'", 10, 17);

    // Act
    const result = formatChange(state);

    // Assert
    expect(result).toBeNull();
  });
});

describe("formatKey", () => {
  it("is bound to Mod-Shift-f", () => {
    // Act
    const result = formatKey.key;

    // Assert
    expect(result).toBe("Mod-Shift-f");
  });

  it("formats the editor", () => {
    // Arrange
    let state = editor("select 1");
    const view = {
      get state() {
        return state;
      },
      dispatch: (spec: TransactionSpec) => (state = state.update(spec).state),
    };

    // Act
    formatKey.run(view as unknown as EditorView);

    // Assert
    expect(state.doc.toString()).toBe("SELECT\n  1");
  });
});

describe("formatEditor", () => {
  let state: EditorState;
  const view = {
    get state() {
      return state;
    },
    dispatch: (spec: TransactionSpec) => (state = state.update(spec).state),
  } as unknown as EditorView;

  beforeEach(() => {
    vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
    usePreferences.setState({ values: defaults });
    state = editor("select 1");
  });

  it("keeps the keyword case when uppercase keywords is off", () => {
    // Arrange
    usePreferences.getState().set("uppercaseKeywords", false);

    // Act
    formatEditor(view);

    // Assert
    expect(state.doc.toString()).toBe("select\n  1");
  });

  it("indents with the chosen tab width", () => {
    // Arrange
    usePreferences.getState().set("tabWidth", 4);

    // Act
    formatEditor(view);

    // Assert
    expect(state.doc.toString()).toBe("SELECT\n    1");
  });
});
