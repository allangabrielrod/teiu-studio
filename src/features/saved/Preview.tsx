import { PostgreSQL, sql } from "@codemirror/lang-sql";
import { syntaxHighlighting } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { EditorView, lineNumbers } from "@codemirror/view";
import { useEffect, useRef } from "react";
import { editorSettings } from "../editor/settings";
import { highlight } from "../editor/SqlEditor";
import { usePreferences } from "../settings/preferences";

/** A query with line numbers and highlighting, which cannot be edited. */
export function Preview({ text }: { text: string }) {
  const host = useRef<HTMLDivElement>(null);
  const values = usePreferences((s) => s.values);
  useEffect(() => {
    const view = new EditorView({
      parent: host.current!,
      state: EditorState.create({
        doc: text,
        extensions: [
          lineNumbers(),
          editorSettings(values),
          sql({ dialect: PostgreSQL }),
          syntaxHighlighting(highlight),
          EditorState.readOnly.of(true),
          EditorView.editable.of(false),
          EditorView.contentAttributes.of({ "aria-label": "SQL" }),
        ],
      }),
    });
    return () => view.destroy();
  }, [text, values]);
  return <div className="sql preview" ref={host} />;
}
