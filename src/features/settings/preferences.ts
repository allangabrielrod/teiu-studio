/**
 * Editor, safety and backup preferences, kept on this computer. Each
 * control in Settings stays disabled until the feature behind it works. The query timeout and
 * the idle disconnect are in force. The confirmation of destructive statements, the read-only
 * default of production and the review of table edits are not preferences.
 */
import { create } from "zustand";

const KEY = "teiu-preferences";

export interface Preferences {
  fontSize: number;
  tabWidth: number;
  autocomplete: boolean;
  uppercaseKeywords: boolean;
  wrapLines: boolean;
  /** `null` adds no limit. */
  rowLimit: number | null;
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
  rowLimit: 100,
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
