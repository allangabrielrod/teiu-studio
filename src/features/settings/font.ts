/** The font chosen for code, handed to the styles as CSS variables. */
import type { Preferences } from "./preferences";

export const DEFAULT_FONT = "Fira Code";
/** Shipped with the app, so they work offline; their licenses are in `src-tauri/licenses`. */
export const bundledFonts = [DEFAULT_FONT, "JetBrains Mono", "Source Code Pro", "IBM Plex Mono"];
/** Families that have an Extra bold face of their own. */
const WITH_EXTRA_BOLD = ["JetBrains Mono", "Source Code Pro"];

/** A font name cannot close its quotes in the style it goes into. */
const clean = (name: string) => name.replace(/[^\p{L}\p{N} _.-]/gu, "").trim();

/** The chosen family's name; empty while another font's name has not been typed. */
export const chosenFont = ({ fontFamily, customFont }: Preferences) => clean(fontFamily === "custom" ? customFont : fontFamily);

/** A font that is not there falls back to Fira Code. */
export function fontStack(values: Preferences): string {
  const name = chosenFont(values);
  const first = name && name !== DEFAULT_FONT ? `'${name}', ` : "";
  return `${first}'${DEFAULT_FONT}', ui-monospace, monospace`;
}

export function codeVariables(values: Preferences): Record<string, string> {
  const { fontSize, lineHeight, fontWeight, ligatures, fontInGrids, tabWidth } = values;
  // The design thickens with an outline the fonts that stop at Bold.
  const outline = fontWeight >= 800 && !WITH_EXTRA_BOLD.includes(chosenFont(values));
  return {
    "--code-font": fontStack(values),
    "--code-size": `${fontSize}px`,
    "--code-line": `${Math.round(fontSize * lineHeight)}px`,
    "--code-weight": String(fontWeight),
    "--code-keyword-weight": String(Math.max(500, fontWeight)),
    "--code-stroke": outline ? "0.35px" : "0px",
    "--code-ligatures": ligatures ? "normal" : "none",
    "--code-tab": String(tabWidth),
    "--grid-font": fontInGrids ? fontStack(values) : `'${DEFAULT_FONT}', monospace`,
  };
}

export function applyFont(values: Preferences, root: HTMLElement = document.documentElement): void {
  for (const [name, value] of Object.entries(codeVariables(values))) root.style.setProperty(name, value);
}

const context = () => document.createElement("canvas").getContext("2d");

/** Whether the webview can draw with this font: it changes the width of a probe text. */
export function fontFound(name: string): boolean {
  if (!name || bundledFonts.includes(name)) return true;
  const canvas = context();
  if (!canvas) return true;
  const width = (font: string) => {
    canvas.font = `40px ${font}`;
    return canvas.measureText("mmmmmmmmmmlli01OW@#").width;
  };
  return ["serif", "monospace"].some((fallback) => width(`'${clean(name)}', ${fallback}`) !== width(fallback));
}

/** The width of one character in the result grid's 12.5px text; `undefined` when unknown. */
export function gridCharacter(values: Preferences): number | undefined {
  if (!values.fontInGrids || bundledFonts.includes(chosenFont(values))) return undefined;
  const canvas = context();
  if (!canvas) return undefined;
  canvas.font = `12.5px ${fontStack(values)}`;
  return canvas.measureText("0").width;
}
