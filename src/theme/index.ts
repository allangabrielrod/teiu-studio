import tokens from "./tokens.json";

export const themes = tokens.color.themes;

function isDark(hex: string): boolean {
  const n = parseInt(hex.slice(1), 16);
  return 0.2126 * (n >> 16) + 0.7152 * ((n >> 8) & 255) + 0.0722 * (n & 255) < 128;
}

/** One `.t-<id>` rule of CSS variables per theme, generated from the design tokens. */
export function themeCss(): string {
  // The spacing scale is the same in every theme; each rule carries it so that one class gives all the tokens.
  const spacing = tokens.spacing.tokens.map((t) => `--${t.name}:${t.value}`).join(";");
  return themes
    .map(({ id }) => {
      const values = tokens.color.tokens.map((t) => [t.name, (t.value as Record<string, string>)[id]]);
      const scheme = isDark(Object.fromEntries(values).bg) ? "dark" : "light";
      return `.t-${id}{${values.map(([n, v]) => `--${n}:${v}`).join(";")};${spacing};color-scheme:${scheme}}`;
    })
    .join("\n");
}

// Each drawing is a chunk of its own, so startup only reads the ones of the theme in use.
const mascots = import.meta.glob<string>("../assets/Logos/logo-animated/*.svg", { query: "?raw", import: "default" });
const walkers = import.meta.glob<string>("../assets/Logos/walk/*.svg", { query: "?raw", import: "default" });
const loaded: Record<string, string> = {};

/** `teiu` also serves the light brand theme. */
const pick = (files: typeof mascots, folder: string, theme: string) => {
  const path = `../assets/Logos/${folder}/${theme}.svg`;
  return path in files ? path : `../assets/Logos/${folder}/teiu.svg`;
};

async function load(files: typeof mascots, folder: string, theme: string) {
  const path = pick(files, folder, theme);
  try {
    loaded[path] ??= await files[path]();
  } catch {
    // The art is decoration: the app works without it.
  }
}

/** Loads the drawings of a theme. Call it before showing the theme, so they never blink out. */
export async function loadArt(theme: string): Promise<void> {
  await Promise.all([load(mascots, "logo-animated", theme), load(walkers, "walk", theme)]);
}

/** Loads the mascot of every theme, for the previews that show them side by side. */
export async function loadMascots(): Promise<void> {
  await Promise.all(themes.map(({ id }) => load(mascots, "logo-animated", id)));
}

/** Empty until `loadArt` or `loadMascots` has loaded it. */
export const mascot = (theme: string) => loaded[pick(mascots, "logo-animated", theme)] ?? "";
/** Empty until `loadArt` has loaded it. */
export const walker = (theme: string) => loaded[pick(walkers, "walk", theme)] ?? "";
