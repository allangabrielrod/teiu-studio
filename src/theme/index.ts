import tokens from "./tokens.json";

export const themes = tokens.color.themes;

function isDark(hex: string): boolean {
  const n = parseInt(hex.slice(1), 16);
  return 0.2126 * (n >> 16) + 0.7152 * ((n >> 8) & 255) + 0.0722 * (n & 255) < 128;
}

/** One `.t-<id>` rule of CSS variables per theme, generated from the design tokens. */
export function themeCss(): string {
  return themes
    .map(({ id }) => {
      const values = tokens.color.tokens.map((t) => [t.name, (t.value as Record<string, string>)[id]]);
      const scheme = isDark(Object.fromEntries(values).bg) ? "dark" : "light";
      return `.t-${id}{${values.map(([n, v]) => `--${n}:${v}`).join(";")};color-scheme:${scheme}}`;
    })
    .join("\n");
}

const mascots = import.meta.glob<string>("../assets/Logos/logo-animated/*.svg", { eager: true, query: "?url", import: "default" });
const walkers = import.meta.glob<string>("../assets/Logos/walk/*.svg", { eager: true, query: "?url", import: "default" });

/** `teiu` also serves the light brand theme. */
const pick = (files: Record<string, string>, folder: string, theme: string) =>
  files[`../assets/Logos/${folder}/${theme}.svg`] ?? files[`../assets/Logos/${folder}/teiu.svg`];

export const mascot = (theme: string) => pick(mascots, "logo-animated", theme);
export const walker = (theme: string) => pick(walkers, "walk", theme);
