// @vitest-environment jsdom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const installedFonts = vi.hoisted(() => vi.fn(async (): Promise<string[]> => []));
vi.mock("../../ipc", () => ({ api: { installedFonts }, toDbError: (e: unknown) => ({ kind: "other", message: String(e) }) }));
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
  const preview = () => host.querySelector(".fprev pre")!.textContent;
  const click = (label: string) => act(async () => host.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!.click());
  const options = () => [...host.querySelectorAll("option")].map((o) => o.textContent);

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
    await act(async () => button("Indent width", "4").click());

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

  it("indents the preview with a dot for each space", async () => {
    // Arrange
    await show();

    // Act
    await act(async () => button("Indent width", "4").click());

    // Assert
    expect(preview()).toContain("····AND");
  });

  it("indents the preview with an arrow when tabs are chosen", async () => {
    // Arrange
    await show();

    // Act
    await act(async () => button("Indent using", "Tabs").click());

    // Assert
    expect(preview()).toContain("→ AND");
  });

  it("makes the font one pixel larger", async () => {
    // Arrange
    await show();

    // Act
    await click("Larger");

    // Assert
    expect(usePreferences.getState().values.fontSize).toBe(14);
  });

  it("stops at the smallest font size", async () => {
    // Arrange
    usePreferences.setState({ values: { ...defaults, fontSize: 10 } });

    // Act
    await show();

    // Assert
    expect(host.querySelector<HTMLButtonElement>('button[aria-label="Smaller"]')!.disabled).toBe(true);
  });

  it("offers the fonts installed on the computer, without repeating the bundled ones", async () => {
    // Arrange
    installedFonts.mockResolvedValueOnce(["Fira Code", "Menlo"]);

    // Act
    await show();

    // Assert
    expect(options()).toEqual(["Fira Code", "JetBrains Mono", "Source Code Pro", "IBM Plex Mono", "Menlo", "Other installed font…"]);
  });

  it("warns when the typed font is not found", async () => {
    // Arrange
    // Every text measures the same, as when no such font exists.
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ measureText: () => ({ width: 100 }) } as never);
    usePreferences.setState({ values: { ...defaults, fontFamily: "custom", customFont: "No Such Mono" } });

    // Act
    await show();

    // Assert
    expect(host.querySelector('[role="alert"]')!.textContent).toContain("Fira Code is used instead");
    vi.restoreAllMocks();
  });
});
