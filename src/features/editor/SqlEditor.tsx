import { acceptCompletion, autocompletion, closeBrackets, completionKeymap, type Completion } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { PostgreSQL, sql } from "@codemirror/lang-sql";
import { bracketMatching, HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { Compartment, EditorState, Prec } from "@codemirror/state";
import { drawSelection, EditorView, highlightSpecialChars, keymap, lineNumbers } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { useEffect, useRef } from "react";
import { useApp } from "../../app/store";
import type { TableColumns } from "../../ipc";
import { usePreferences, type Preferences } from "../settings/preferences";
import { formatKey } from "./format";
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

function columnSuggestion({ name, dataType }: TableColumns["columns"][number]): Completion {
  const option = { label: name, type: "property", detail: dataType };
  // Inserted quoted when PostgreSQL would otherwise read another name.
  return /^[a-z_][a-z_\d]*$/.test(name) ? option : { ...option, apply: `"${name.replace(/"/g, '""')}"` };
}

export function sqlSupport(tables: TableColumns[]) {
  const schema = Object.fromEntries(tables.map((t) => [`${t.schema}.${t.table}`, t.columns.map(columnSuggestion)]));
  return sql({ dialect: PostgreSQL, schema, defaultSchema: "public", upperCaseKeywords: true });
}

/** The selected text, or the whole script. */
export function textToRun(view: EditorView): string {
  const { from, to } = view.state.selection.main;
  return from === to ? view.state.doc.toString() : view.state.sliceDoc(from, to);
}

export function SqlEditor({ tables, viewRef }: { tables: TableColumns[]; viewRef: React.RefObject<EditorView | null> }) {
  const tabId = useApp((s) => s.tabId);
  const values = usePreferences((s) => s.values);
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
            formatKey,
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
    viewRef.current?.dispatch({ effects: language.reconfigure(sqlSupport(tables)) });
  }, [tables, tabId, viewRef]);

  // A tab kept from before has the preferences it was created with.
  useEffect(() => {
    viewRef.current?.dispatch({ effects: preferred.reconfigure(preferences(values)) });
  }, [values, tabId, viewRef]);

  return <div className="sql" ref={host} />;
}
