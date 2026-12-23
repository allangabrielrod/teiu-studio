import { autocompletion, closeBrackets, completionKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { PostgreSQL, sql } from "@codemirror/lang-sql";
import { bracketMatching, HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { Compartment, EditorState, Prec } from "@codemirror/state";
import { drawSelection, EditorView, highlightSpecialChars, keymap, lineNumbers } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { useEffect, useRef } from "react";
import { useApp } from "../../app/store";
import type { TableColumns } from "../../ipc";
import { formatKey } from "./format";

export const highlight = HighlightStyle.define([
  { tag: tags.keyword, color: "var(--accent)", fontWeight: "500" },
  { tag: [tags.string, tags.special(tags.string)], color: "var(--string)" },
  { tag: tags.comment, color: "var(--muted)" },
]);

const language = new Compartment();

function sqlSupport(tables: TableColumns[]) {
  const schema = Object.fromEntries(tables.map((t) => [`${t.schema}.${t.table}`, t.columns]));
  return sql({ dialect: PostgreSQL, schema, defaultSchema: "public", upperCaseKeywords: true });
}

/** The selected text, or the whole script. */
export function textToRun(view: EditorView): string {
  const { from, to } = view.state.selection.main;
  return from === to ? view.state.doc.toString() : view.state.sliceDoc(from, to);
}

export function SqlEditor({ tables, viewRef }: { tables: TableColumns[]; viewRef: React.RefObject<EditorView | null> }) {
  const tabId = useApp((s) => s.tabId);
  const host = useRef<HTMLDivElement>(null);
  /** Keeps each tab's cursor and undo history while another one is shown. */
  const states = useRef(new Map<number, EditorState>());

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
          lineNumbers(), history(), drawSelection(), highlightSpecialChars(), bracketMatching(), closeBrackets(), autocompletion(),
          keymap.of([...completionKeymap, ...defaultKeymap, ...historyKeymap, indentWithTab]),
          syntaxHighlighting(highlight),
          language.of(sqlSupport([])),
          EditorView.contentAttributes.of({ "aria-label": "SQL", autocapitalize: "off", spellcheck: "false" }),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) useApp.getState().setSql(tabId, u.state.doc.toString());
            if (u.docChanged || u.selectionSet) select(u.state);
          }),
        ],
      });
    const view = new EditorView({ state: states.current.get(tabId) ?? create(), parent: host.current! });
    viewRef.current = view;
    select(view.state);
    view.focus();
    return () => {
      states.current.set(tabId, view.state);
      view.destroy();
      viewRef.current = null;
    };
  }, [tabId, viewRef]);

  useEffect(() => {
    viewRef.current?.dispatch({ effects: language.reconfigure(sqlSupport(tables)) });
  }, [tables, tabId, viewRef]);

  return <div className="sql" ref={host} />;
}
