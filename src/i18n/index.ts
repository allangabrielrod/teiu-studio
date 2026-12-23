/** English (US) is the source and default language; catalogs are keyed by the English text. */
import es from "./locales/es.json";
import ptBR from "./locales/pt-BR.json";
import zhCN from "./locales/zh-CN.json";
import { extra } from "./extra";

export const languages = [
  { id: "en-US", name: "English (US)" },
  { id: "pt-BR", name: "Português (Brasil)" },
  { id: "es", name: "Español" },
  { id: "zh-CN", name: "简体中文" },
] as const;

export type Language = (typeof languages)[number]["id"];

const column = { "pt-BR": 0, es: 1, "zh-CN": 2 } as const;
const catalogs: Record<string, Record<string, string>> = { "pt-BR": ptBR, es, "zh-CN": zhCN };

export function translate(language: Language, key: string, ...args: (string | number)[]): string {
  const text =
    language === "en-US" ? key : (catalogs[language][key] ?? extra[key]?.[column[language]] ?? key);
  return text.replace(/\{(\d+)\}/g, (match, i) => (i in args ? String(args[Number(i)]) : match));
}
