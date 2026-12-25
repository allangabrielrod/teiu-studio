import { acceptCompletion, autocompletion, closeBrackets, completionKeymap, type Completion } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { Cassandra, MSSQL, MySQL, PLSQL, PostgreSQL, sql, type SQLNamespace } from "@codemirror/lang-sql";
import { bracketMatching, HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { Compartment, EditorState, Prec } from "@codemirror/state";
import { drawSelection, EditorView, highlightSpecialChars, keymap, lineNumbers } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { useEffect, useRef } from "react";
import { useActive, useApp, useDatabaseName } from "../../app/store";
import { engineOf, worksWith } from "../../app/engines";
import { translate, type Language } from "../../i18n";
import type { TableColumns, Engine } from "../../ipc";
import { usePreferences, type Preferences } from "../settings/preferences";
import { formatEditor, formatKey } from "./format";
import { editorSettings } from "./settings";

export const highlight = HighlightStyle.define([
  { tag: tags.keyword, color: "var(--accent)", fontWeight: "500" },
  { tag: [tags.string, tags.special(tags.string)], color: "var(--string)" },
  { tag: tags.comment, color: "var(--muted)" },
]);

const language = new Compartment();
const preferred = new Compartment();

/** With autocomplete off, suggestions still open on request (Ctrl Space). */
const preferences = (values: Preferences) => [editorSettings(values), autocompletion({ icons: false, activateOnTyping: values.autocomplete })];

/**
 * Cursor, selection and undo history of each tab. It lives outside the component, which is
 * unmounted while another tab or screen is shown.
 */
const states = new Map<number, EditorState>();

/** Inserted quoted when the server would otherwise read another name. */
function nameSuggestion(label: string, type: string, detail: string, engine: Engine): Completion {
  const option = { label, type, detail };
  // MySQL and SQL Server keep the case of a name; PostgreSQL and Cassandra fold an unquoted one
  // to lower case, and Oracle to upper case.
  const plain = engine === "postgres" || engine === "cassandra" ? /^[a-z_][a-z_\d]*$/ : engine === "oracle" ? /^[A-Z][A-Z\d_$#]*$/ : /^[A-Za-z_][\w$]*$/;
  if (plain.test(label)) return option;
  const [open, close] = engine === "mysql" ? ["`", "`"] : engine === "sqlserver" ? ["[", "]"] : ['"', '"'];
  return { ...option, apply: `${open}${label.split(close).join(close + close)}${close}` };
}

/** lang-sql reads an unescaped dot in a name as a separator. */
const namespaceKey = (name: string) => name.replace(/\./g, "\\.");

/**
 * `database` is the one a MySQL or CQL script runs on, and the user of an Oracle connection; the default
 * schema of PostgreSQL is `public`, and of SQL Server `dbo`.
 */
export function sqlSupport(tables: TableColumns[], locale: Language = "en-US", engine: Engine = "postgres", database = "") {
  const defaultSchema = engine === "mysql" || engine === "cassandra" ? database : engine === "oracle" ? database.toUpperCase() : engine === "sqlserver" ? "dbo" : "public";
  const namespace = (name: string, detail: string, children: SQLNamespace) =>
    [namespaceKey(name), { self: nameSuggestion(name, "type", translate(locale, detail), engine), children }] as const;
  // lang-sql always suggests the default schema, so it is described even when it has no tables.
  const schemas = new Set([defaultSchema, ...tables.map((t) => t.schema)].filter(Boolean));
  const schema = Object.fromEntries([...schemas].map((name) => {
    const relations = tables.filter((t) => t.schema === name).map((t) =>
      namespace(t.table, t.view ? "View" : "Table", t.columns.map((c) => nameSuggestion(c.name, "property", c.dataType, engine))));
    return namespace(name, "Schema", Object.fromEntries(relations));
  }));
  return sql({
    dialect: engine === "mysql" ? MySQL : engine === "sqlserver" ? MSSQL : engine === "oracle" ? PLSQL : engine === "cassandra" ? Cassandra : PostgreSQL,
    schema,
    defaultSchema: defaultSchema || undefined,
    upperCaseKeywords: true,
    // The boost is lang-sql's own: names come before keywords.
    keywordCompletion: (label, type) => ({ label, type, detail: translate(locale, "Keyword"), boost: -1 }),
  });
}

/** The selected text, or the whole script. */
export function textToRun(view: EditorView): string {
  const { from, to } = view.state.selection.main;
  return from === to ? view.state.doc.toString() : view.state.sliceDoc(from, to);
}

export function SqlEditor({ tables, viewRef }: { tables: TableColumns[]; viewRef: React.RefObject<EditorView | null> }) {
  const tabId = useApp((s) => s.tabId);
  const values = usePreferences((s) => s.values);
  const locale = useApp((s) => s.language);
  const active = useActive();
  const engine = active?.engine;
  const name = useDatabaseName();
  // An Oracle user's own schema is the one read without a prefix.
  const database = engine === "oracle" ? (active?.user ?? "") : name;
  const host = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const select = (state: EditorState) => {
      const { from, to } = state.selection.main;
      useApp.getState().setSelection(state.sliceDoc(from, to));
    };
    const create = () =>
      EditorState.create({
        doc: useApp.getState().tabs.find((t) => t.id === tabId)?.sql ?? "",
        extensions: [
          Prec.highest(keymap.of([
            { key: "Mod-Enter", run: (view) => { void useApp.getState().run(textToRun(view)); return true; } },
            { ...formatKey, run: (view) => {
              const { connections, activeId } = useApp.getState();
              const engine = engineOf(connections.find((c) => c.id === activeId));
              if (worksWith(engine, "format")) formatEditor(view, engine.id);
              return true;
            } },
          ])),
          lineNumbers(), history(), drawSelection(), highlightSpecialChars(), bracketMatching(), closeBrackets(),
          preferred.of(preferences(usePreferences.getState().values)),
          // Tab inserts the suggestion, and indents when none is shown.
          keymap.of([{ key: "Tab", run: acceptCompletion }, ...completionKeymap, ...defaultKeymap, ...historyKeymap, indentWithTab]),
          syntaxHighlighting(highlight),
          language.of(sqlSupport([])),
          EditorView.contentAttributes.of({ "aria-label": "SQL", autocapitalize: "off", spellcheck: "false" }),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) useApp.getState().setSql(tabId, u.state.doc.toString());
            if (u.docChanged || u.selectionSet) select(u.state);
          }),
        ],
      });
    const view = new EditorView({ state: states.get(tabId) ?? create(), parent: host.current! });
    viewRef.current = view;
    select(view.state);
    view.focus();
    return () => {
      states.set(tabId, view.state);
      // Closed tabs are forgotten.
      const open = useApp.getState().tabs;
      for (const id of states.keys()) if (!open.some((t) => t.id === id)) states.delete(id);
      view.destroy();
      viewRef.current = null;
    };
  }, [tabId, viewRef]);

  useEffect(() => {
    viewRef.current?.dispatch({ effects: language.reconfigure([
      // Redis commands are not SQL.
      engine === "redis"
        ? EditorView.contentAttributes.of({ "aria-label": translate(locale, "Redis commands") })
        : sqlSupport(tables, locale, engine, database),
      // CodeMirror's own label for the list of suggestions.
      EditorState.phrases.of({ Completions: translate(locale, "Completions") }),
    ]) });
  }, [tables, locale, engine, database, tabId, viewRef]);

  // A tab kept from before has the preferences it was created with.
  useEffect(() => {
    viewRef.current?.dispatch({ effects: preferred.reconfigure(preferences(values)) });
  }, [values, tabId, viewRef]);

  return <div className="sql" ref={host} />;
}
