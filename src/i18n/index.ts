/** English (US) is the source and default language; catalogs are keyed by the English text. */
export const languages = [
  { id: "en-US", name: "English (US)" },
  { id: "pt-BR", name: "Português (Brasil)" },
  { id: "es", name: "Español" },
  { id: "zh-CN", name: "简体中文" },
  { id: "ja", name: "日本語" },
  { id: "de", name: "Deutsch" },
  { id: "it", name: "Italiano" },
  { id: "fr", name: "Français" },
  { id: "ko", name: "한국어" },
  { id: "nl", name: "Nederlands" },
  { id: "he", name: "עברית" },
  { id: "ru", name: "Русский" },
] as const;

export type Language = (typeof languages)[number]["id"];

/** The side the interface is read from. */
export const direction = (language: Language) => (language === "he" ? "rtl" : "ltr");

type Catalog = Record<string, string>;

/** `locales/` comes from the design system; `app/` has the app's own strings. */
const files = import.meta.glob<Catalog>("./{locales,app}/*.json", { import: "default", eager: true });

export const catalogs: Record<string, Catalog> = Object.fromEntries(
  languages.slice(1).map(({ id }) => [id, { ...files[`./app/${id}.json`], ...files[`./locales/${id}.json`] }]),
);

export function translate(language: Language, key: string, ...args: (string | number)[]): string {
  const text = language === "en-US" ? key : (catalogs[language][key] ?? key);
  return text.replace(/\{(\d+)\}/g, (match, i) => (i in args ? String(args[Number(i)]) : match));
}
