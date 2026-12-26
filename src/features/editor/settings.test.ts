// @vitest-environment jsdom
import { indentWithTab } from "@codemirror/commands";
import { indentUnit } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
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

  it("indents with a tab character when asked to", () => {
    // Act
    const view = editor({ indentWith: "tabs", tabWidth: 8 });

    // Assert
    expect(view.state.facet(indentUnit)).toBe("\t");
  });

  it("shows the code in the chosen family", () => {
    // Act
    const view = editor({ fontFamily: "JetBrains Mono" });

    // Assert
    expect(view.dom.style.getPropertyValue("--code-font")).toContain("JetBrains Mono");
  });

  it("lets Tab leave the editor after Esc", () => {
    // Arrange
    const view = new EditorView({ parent: document.body, state: EditorState.create({ extensions: [editorSettings(defaults), keymap.of([indentWithTab])] }) });
    const press = (key: string, keyCode: number) => {
      const event = new KeyboardEvent("keydown", { key, keyCode, cancelable: true, bubbles: true });
      view.contentDOM.dispatchEvent(event);
      return event;
    };
    press("Escape", 27);

    // Act
    const tab = press("Tab", 9);

    // Assert
    expect(tab.defaultPrevented).toBe(false);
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
