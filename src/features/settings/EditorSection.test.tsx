// @vitest-environment jsdom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => ({ kind: "other", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
// jsdom lays nothing out.
Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect = () => new DOMRect();

const { sections } = await import("./Settings");
const { defaults, usePreferences } = await import("./preferences");

const Editor = sections.find((s) => s.id === "editor")!.component;

describe("Editor section", () => {
  let host: HTMLElement;
  let root: Root;
  const show = () => act(async () => root.render(createElement(Editor)));
  const button = (group: string, label: string) =>
    [...host.querySelectorAll<HTMLButtonElement>(`[aria-label="${group}"] button`)].find((b) => b.textContent === label)!;
  const preview = () => host.querySelector(".editor-preview .cm-content")!.textContent;

  beforeEach(() => {
    usePreferences.setState({ values: defaults });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("keeps the value picked in a control", async () => {
    // Arrange
    await show();

    // Act
    await act(async () => button("Tab width", "4").click());

    // Assert
    expect(usePreferences.getState().values.tabWidth).toBe(4);
  });

  it("offers no way to lift the row limit", async () => {
    // Act
    await show();

    // Assert
    const offered = [...host.querySelectorAll('[aria-label="Row limit"] button')].map((b) => b.textContent);
    expect(offered).toEqual(["100", "500", "1000"]);
  });

  it("shows the preview with the keyword case that Format would use", async () => {
    // Arrange
    await show();

    // Act
    await act(async () => usePreferences.getState().set("uppercaseKeywords", false));

    // Assert
    expect(preview()).toContain("select");
  });

  it("shows the preview in the chosen font size", async () => {
    // Arrange
    await show();

    // Act
    await act(async () => usePreferences.getState().set("fontSize", 15));

    // Assert
    expect(host.querySelector<HTMLElement>(".editor-preview .cm-editor")!.style.fontSize).toBe("15px");
  });
});
