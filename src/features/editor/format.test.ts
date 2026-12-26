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

describe("formatSql for MySQL", () => {
  const mysql = { engine: "mysql" } as const;

  it("lays out a query with uppercase reserved words", () => {
    // Act
    const result = formatSql("select `id` from users where id=1", mysql);

    // Assert
    expect(result).toBe("SELECT\n  `id`\nFROM\n  users\nWHERE\n  id = 1");
  });

  it.each([
    ["backquoted name", "select `a  from``b` from t", "`a  from``b`"],
    ["string with a backslash escape", "select 'it\\'s  from'", "'it\\'s  from'"],
    ["double-quoted string", 'select "say \\"select\\"  from"', '"say \\"select\\"  from"'],
    ["hash comment", "select 1 # From  here\nfrom t", "# From  here\n"],
    ["dash comment", "select 1 -- From  here\nfrom t", "-- From  here\n"],
    ["double minus", "select 1--a", "--a"],
    ["executable comment", "/*!40101 set @a='*' */;", "/*!40101 set @a='*' */"],
    ["hint comment", "select /*+ max_execution_time(10) */ 1", "/*+ max_execution_time(10) */"],
    ["user variable", "select @From:=1", "@From := 1"],
    ["system variable", "select @@global.max_connections", "@@global.max_connections"],
    ["user and host", "grant select on *.* to 'u'@'%'", "'u'@'%'"],
    ["call with no space before its parenthesis", "select count(*) from t", "count(*)"],
    ["name apart from its parenthesis", "select count (*) from t", "count ("],
    ["table name that is a keyword elsewhere", "select * from events", "events"],
    ["table named end", "select 1 from end", "  end"],
    ["reserved word used after a dot", "select t.order from t", "t.order"],
    ["null-safe operator", "select a<=>b", "a <=> b"],
  ])("leaves a %s intact", (_name, script, kept) => {
    // Act
    const result = formatSql(script, mysql);

    // Assert
    expect(result).toContain(kept);
  });

  it.each([
    ["the end of a CASE", "select case when 1 then 2 end", "END"],
    ["the offset of a LIMIT", "select 1 limit 2 offset 3", "OFFSET"],
  ])("uppercases %s", (_name, script, word) => {
    // Act
    const result = formatSql(script, mysql);

    // Assert
    expect(result).toContain(word);
  });

  it.each([
    ["a DELIMITER command", "delimiter $$\nselect 1$$"],
    ["a client command", "select 1\\G"],
    ["an unterminated string", "select 'a\\'"],
    ["an unterminated backquote", "select `a"],
    ["an unterminated comment", "select 1 /* a"],
    ["an executable comment with a quoted end", "/*! select '*/' */"],
    ["a name that starts with a digit", "select 1abc from t"],
  ])("refuses %s", (_name, script) => {
    // Act
    const result = formatSql(script, mysql);

    // Assert
    expect(result).toBeNull();
  });
});

describe("formatSql for an engine without a dialect", () => {
  it("refuses the script", () => {
    // Act
    const result = formatSql("select 1", { engine: "redis" });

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

describe("formatSql for SQL Server", () => {
  const tsql = (script: string) => formatSql(script, { engine: "sqlserver" });

  it("lays out a query with uppercase keywords", () => {
    // Act
    const result = tsql("select top 5 [Id], name from dbo.users with (nolock)");

    // Assert
    expect(result).toBe("SELECT\n  TOP 5 [Id],\n  name\nFROM\n  dbo.users\nWITH\n  (nolock)");
  });

  it.each([
    ["bracketed name with a bracket", "select [a]]  from] from t", "[a]]  from]"],
    ["national string", "select N'it''s  from\n go\n where'", "N'it''s  from\n go\n where'"],
    ["quoted name", 'select "Select  From" from t', '"Select  From"'],
    ["nested block comment", "select /* a /* b */ select */ 1", "/* a /* b */ select */"],
    ["line comment", "select 1 -- From  here\nfrom t", "-- From  here\n"],
    ["variable", "declare @Select_Me int = 1 select @Select_Me", "@Select_Me"],
    ["system variable", "select @@RowCount", "@@RowCount"],
    ["pseudo column", "select $action", "$action"],
    ["temporary table", "select * into ##Tmp from #Other", "##Tmp"],
    ["name that is not reserved", "select Value from Sys.Objects", "Value\nFROM\n  Sys.Objects"],
    ["compound operator", "update t set a+=1, b^=2 where c!<3", "a += 1"],
    ["static method", "select hierarchyid::GetRoot()", "hierarchyid::GetRoot"],
  ])("leaves a %s intact", (_name, script, kept) => {
    // Act
    const result = tsql(script);

    // Assert
    expect(result).toContain(kept);
  });

  it("formats each batch and keeps the GO lines", () => {
    // Act
    const result = tsql("select 1\ngo 2 -- twice\n\nselect 2\nGO");

    // Assert
    expect(result).toBe("SELECT\n  1\ngo 2 -- twice\n\nSELECT\n  2\nGO");
  });

  it.each([
    ["an unterminated string", "select 'a from t"],
    ["an unterminated bracket", "select [a from t"],
    ["an unterminated nested comment", "select /* a /* b */ 1"],
    ["a sqlcmd variable", "select '1' from $(table)"],
    ["a sqlcmd command", ":setvar a 1\nselect 1"],
    ["a line that starts with go and is not a separator", "select 1\ngo;\nselect 2"],
    ["a number glued to a name", "select 1from t"],
    ["a blank that is not ASCII", "select\u00a01"],
  ])("refuses %s", (_name, script) => {
    // Act
    const result = tsql(script);

    // Assert
    expect(result).toBeNull();
  });

  it("never moves a column alias named go onto a line of its own", () => {
    // Act
    const result = tsql("select a as x, go from t");

    // Assert
    expect(result).toBeNull();
  });
});

describe("formatSql for CQL", () => {
  const cql = (script: string) => formatSql(script, { engine: "cassandra" });

  it("puts ALLOW FILTERING on a line of its own", () => {
    // Act
    const result = cql("select * from t where a = 1 allow filtering");

    // Assert
    expect(result).toBe("SELECT\n  *\nFROM\n  t\nWHERE\n  a = 1\nALLOW FILTERING");
  });

  it("keeps a UUID and a duration whole", () => {
    // Act
    const result = cql("select * from t where k = 550e8400-e29b-41d4-a716-446655440000 and d = -1mo2d");

    // Assert
    expect(result).toContain("k = 550e8400-e29b-41d4-a716-446655440000\n  AND d = -1mo2d");
  });

  it("keeps a collection type and a map literal as written", () => {
    // Act
    const result = cql("alter table t add m frozen<list<int>>; update t set n = {'a': 1} where k = 1");

    // Assert
    expect(result).toContain("frozen<list<int>>");
    expect(result).toContain("{'a': 1}");
  });

  it("leaves a script with an unclosed comment alone", () => {
    // Act
    const result = cql("select 1 /* open");

    // Assert
    expect(result).toBeNull();
  });
});

describe("indentation of Format", () => {
  it("indents with tabs when asked to", () => {
    // Act
    const result = formatSql("select 1", { useTabs: true });

    // Assert
    expect(result).toBe("SELECT\n\t1");
  });
});
