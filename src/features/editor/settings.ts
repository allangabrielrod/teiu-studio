/** The preferences of the Settings screen that change how code is shown. */
import { indentUnit } from "@codemirror/language";
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView, ViewPlugin } from "@codemirror/view";
import { codeVariables } from "../settings/font";
import type { Preferences } from "../settings/preferences";

/** A font loads when first used, after the editor has measured its lines. */
const remeasureOnFontLoad = ViewPlugin.define((view) => {
  const measure = () => view.requestMeasure();
  document.fonts?.addEventListener("loadingdone", measure);
  return { destroy: () => document.fonts?.removeEventListener("loadingdone", measure) };
});

/** What one level of indentation is written as. */
export const indentText = ({ indentWith, tabWidth }: Preferences) => (indentWith === "tabs" ? "\t" : " ".repeat(tabWidth));

export function editorSettings(values: Preferences): Extension {
  const variables = Object.entries(codeVariables(values)).map(([name, value]) => `${name}: ${value}`);
  return [
    // Inline, to win over the app's styles. A change also makes the editor measure again.
    EditorView.editorAttributes.of({ style: [`font-size: ${values.fontSize}px`, ...variables].join("; ") }),
    EditorState.tabSize.of(values.tabWidth),
    indentUnit.of(indentText(values)),
    remeasureOnFontLoad,
    values.wrapLines ? EditorView.lineWrapping : [],
  ];
}
