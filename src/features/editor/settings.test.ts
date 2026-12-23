// @vitest-environment jsdom
import { indentUnit } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import { defaults, type Preferences } from "../settings/preferences";
import { editorSettings } from "./settings";

const editor = (chosen: Partial<Preferences>) =>
  new EditorView({ state: EditorState.create({ extensions: [editorSettings({ ...defaults, ...chosen })] }) });

describe("editorSettings", () => {
  it("sizes the code with the chosen font size", () => {
    // Act
    const view = editor({ fontSize: 17 });

    // Assert
    expect(view.dom.style.fontSize).toBe("17px");
  });

  it("shows a tab as wide as chosen", () => {
    // Act
    const view = editor({ tabWidth: 4 });

    // Assert
    expect(view.state.tabSize).toBe(4);
  });

  it("indents with the chosen number of spaces", () => {
    // Act
    const view = editor({ tabWidth: 4 });

    // Assert
    expect(view.state.facet(indentUnit)).toBe("    ");
  });

  it("wraps long lines when asked to", () => {
    // Act
    const view = editor({ wrapLines: true });

    // Assert
    expect(view.lineWrapping).toBe(true);
  });

  it("does not wrap long lines by default", () => {
    // Act
    const view = editor({});

    // Assert
    expect(view.lineWrapping).toBe(false);
  });
});
