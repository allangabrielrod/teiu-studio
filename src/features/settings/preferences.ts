/**
 * Editor, safety and backup preferences, kept on this computer. A control in Settings stays
 * disabled until the feature behind it works. The confirmation of destructive statements, the
 * read-only default of production and the review of table edits are not preferences, and
 * neither are a backup's verification and its schedule, which each connection has its own.
 */
import { create } from "zustand";

const KEY = "teiu-preferences";

export const FONT_SIZE = { min: 10, max: 24 };
export const LINE_HEIGHTS = [1.4, 1.7, 2] as const;
export const FONT_WEIGHTS = [400, 500, 700, 800] as const;
export const INDENT_WIDTHS = [2, 4, 8] as const;

export interface Preferences {
  /** A font's name, or `custom` for the one typed in `customFont`. */
  fontFamily: string;
  customFont: string;
  /** In pixels. */
  fontSize: number;
  /** A multiple of the font size. */
  lineHeight: number;
  fontWeight: number;
  ligatures: boolean;
  /** The family, not the size, also applies to result grids. */
  fontInGrids: boolean;
  indentWith: "spaces" | "tabs";
  /** Columns per indent level, and of a tab character. */
  tabWidth: number;
  autocomplete: boolean;
  uppercaseKeywords: boolean;
  wrapLines: boolean;
  /** Rows kept from each result of a query. The SQL is never changed. */
  /** In seconds; `null` is off. */
  queryTimeout: number | null;
  /** In minutes; `null` is never. */
  idleDisconnect: number | null;
  /** For a new schedule; `null` keeps all. */
  backupsToKeep: number | null;
  compressBackups: boolean;
  encryptBackups: boolean;
  /** Seconds between readings of the Redis keys screen; 0 is off. */
  keysRefresh: number;
  /** The interval picked, kept while auto refresh is off. */
  keysInterval: number;
  /** In pixels, the width of its list of keys. */
  keysListWidth: number;
  /** At launch and once a day. */
  autoUpdateCheck: boolean;
  /** Downloads a found update; installing is always asked for. */
  autoUpdateDownload: boolean;
}

export const defaults: Preferences = {
  fontFamily: "Fira Code",
  customFont: "",
  fontSize: 13,
  lineHeight: 1.7,
  fontWeight: 400,
  ligatures: true,
  fontInGrids: true,
  indentWith: "spaces",
  tabWidth: 2,
  autocomplete: true,
  uppercaseKeywords: true,
  wrapLines: false,
  queryTimeout: 30,
  idleDisconnect: 30,
  backupsToKeep: 7,
  compressBackups: true,
  encryptBackups: false,
  keysRefresh: 0,
  keysInterval: 5,
  keysListWidth: 320,
  autoUpdateCheck: true,
  autoUpdateDownload: false,
};

export const KEY_REFRESH = [0, 1, 5, 10, 30] as const;

/** What "Restore defaults" of the editor font puts back. */
const fontKeys = ["fontFamily", "customFont", "fontSize", "lineHeight", "fontWeight", "ligatures", "fontInGrids"] as const;

/** A stored number outside what Settings offers would leave no control selected. */
function offered(values: Preferences): Preferences {
  const size = Math.round(Number(values.fontSize));
  const oneOf = (list: readonly number[], value: number, fallback: number) => (list.includes(value) ? value : fallback);
  return {
    ...values,
    fontSize: size >= FONT_SIZE.min && size <= FONT_SIZE.max ? size : defaults.fontSize,
    tabWidth: oneOf(INDENT_WIDTHS, values.tabWidth, defaults.tabWidth),
    lineHeight: oneOf(LINE_HEIGHTS, values.lineHeight, defaults.lineHeight),
    fontWeight: oneOf(FONT_WEIGHTS, values.fontWeight, defaults.fontWeight),
    keysRefresh: oneOf(KEY_REFRESH, values.keysRefresh, defaults.keysRefresh),
    keysInterval: oneOf(KEY_REFRESH.filter(Boolean), values.keysInterval, defaults.keysInterval),
    keysListWidth: Number(values.keysListWidth) || defaults.keysListWidth,
  };
}

function load(): Preferences {
  try {
    return offered({ ...defaults, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") });
  } catch {
    return defaults;
  }
}

interface State {
  values: Preferences;
  set<K extends keyof Preferences>(key: K, value: Preferences[K]): void;
  restoreFont(): void;
}

export const usePreferences = create<State>()((set, get) => ({
  values: load(),
  set(key, value) {
    const values = { ...get().values, [key]: value };
    localStorage.setItem(KEY, JSON.stringify(values));
    set({ values });
  },
  restoreFont() {
    const values = { ...get().values, ...Object.fromEntries(fontKeys.map((key) => [key, defaults[key]])) };
    localStorage.setItem(KEY, JSON.stringify(values));
    set({ values });
  },
}));
