/** The preferences of the Settings screen that change how code is shown. */
import { indentUnit } from "@codemirror/language";
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import type { Preferences } from "../settings/preferences";

export function editorSettings({ fontSize, tabWidth, wrapLines }: Preferences): Extension {
  return [
    // Inline, to win over the app's styles. The line height follows in CSS.
    EditorView.editorAttributes.of({ style: `font-size: ${fontSize}px` }),
    EditorState.tabSize.of(tabWidth),
    indentUnit.of(" ".repeat(tabWidth)),
    wrapLines ? EditorView.lineWrapping : [],
  ];
}
