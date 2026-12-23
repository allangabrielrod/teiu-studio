/**
 * Editor, safety and backup preferences, kept on this computer. A control in Settings stays
 * disabled until the feature behind it works. The confirmation of
 * destructive statements and the read-only default of production are not preferences.
 */
import { create } from "zustand";

const KEY = "teiu-preferences";

export interface Preferences {
  fontSize: number;
  tabWidth: number;
  autocomplete: boolean;
  uppercaseKeywords: boolean;
  wrapLines: boolean;
  /** Rows kept from each result of a query. The SQL is never changed. */
  rowLimit: number;
  reviewEdits: boolean;
  /** In seconds; `null` is off. */
  queryTimeout: number | null;
  /** In minutes; `null` is never. */
  idleDisconnect: number | null;
  backupSchedule: "off" | "daily" | "weekly";
  /** `null` keeps all. */
  backupsToKeep: number | null;
  compressBackups: boolean;
  verifyBackups: boolean;
  encryptBackups: boolean;
}

export const defaults: Preferences = {
  fontSize: 13,
  tabWidth: 2,
  autocomplete: true,
  uppercaseKeywords: true,
  wrapLines: false,
  rowLimit: 1000,
  reviewEdits: true,
  queryTimeout: 30,
  idleDisconnect: 30,
  backupSchedule: "daily",
  backupsToKeep: 7,
  compressBackups: true,
  verifyBackups: true,
  encryptBackups: false,
};

function load(): Preferences {
  try {
    return { ...defaults, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") };
  } catch {
    return defaults;
  }
}

interface State {
  values: Preferences;
  set<K extends keyof Preferences>(key: K, value: Preferences[K]): void;
}

export const usePreferences = create<State>()((set, get) => ({
  values: load(),
  set(key, value) {
    const values = { ...get().values, [key]: value };
    localStorage.setItem(KEY, JSON.stringify(values));
    set({ values });
  },
}));
