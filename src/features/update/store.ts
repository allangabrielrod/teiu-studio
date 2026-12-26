/** What is known of a newer version and what is being done about it. Nothing installs
 * or restarts without the user asking. */
import { create } from "zustand";
import { api, toDbError, type DbError, type UpdateInfo, type UpdateProgress } from "../../ipc";
import { useApp } from "../../app/store";
import { usePreferences } from "../settings/preferences";

export type Status = "idle" | "checking" | "current" | "available" | "downloading" | "ready" | "onQuit" | "installing" | "error";
export interface Failure {
  during: "check" | "download" | "install";
  error: DbError;
}

const BAD_SIGNATURE = "The signature does not match, so nothing was installed.";
/** Its message already says that nothing was installed. */
export const badSignature = ({ error }: Failure) => error.message === BAD_SIGNATURE;

export function failureTitle(failure: Failure) {
  const { during } = failure;
  if (badSignature(failure)) return "The update could not be verified";
  if (during === "check") return "Could not check for updates";
  return during === "download" ? "The download failed" : "The update could not be installed";
}

const LAST_CHECK = "teiu-update-checked";
const SKIPPED = "teiu-update-skipped";
export const DAY = 24 * 60 * 60 * 1000;

const storedTime = () => Number(localStorage.getItem(LAST_CHECK)) || null;

interface State {
  status: Status;
  info: UpdateInfo | null;
  progress: UpdateProgress | null;
  failure: Failure | null;
  lastCheck: number | null;
  skipped: string | null;
  /** Whether the dialog is open. */
  dialog: boolean;
  show(open: boolean): void;
  /** A `manual` check reports its failure and also offers a skipped version. */
  check(manual: boolean): Promise<void>;
  download(): Promise<void>;
  cancel(): Promise<void>;
  skip(): void;
  installOnQuit(): Promise<void>;
  restart(): Promise<void>;
  retry(): Promise<void>;
  /** Puts a failure away, back to the update if one is known. */
  dismiss(): void;
}

/** Stops saving the tabs as they change. */
let stopKeeping: (() => void) | null = null;

const session = () => {
  const { tabs, tabId } = useApp.getState();
  return { tabs, tabId };
};

function stopKeepingTabs() {
  stopKeeping?.();
  stopKeeping = null;
}

export const useUpdate = create<State>()((set, get) => ({
  status: "idle",
  info: null,
  progress: null,
  failure: null,
  lastCheck: storedTime(),
  skipped: localStorage.getItem(SKIPPED),
  dialog: false,
  show: (dialog) => set({ dialog }),

  async check(manual) {
    const { status, info, failure } = get();
    // What is under way or already downloaded is not asked about again.
    if (["checking", "downloading", "ready", "onQuit", "installing"].includes(status)) return;
    set({ status: "checking", failure: null });
    try {
      const found = await api.checkUpdate();
      const lastCheck = Date.now();
      localStorage.setItem(LAST_CHECK, String(lastCheck));
      set({ lastCheck });
      if (!found) return set({ status: "current", info: null, dialog: false });
      const skipped = found.version === get().skipped;
      if (skipped && !manual) return set({ status: "idle", info: null });
      set({ status: "available", info: found });
      if (!skipped && usePreferences.getState().values.autoUpdateDownload) await get().download();
    } catch (error) {
      // An automatic check that fails changes nothing and says nothing.
      if (manual) set({ status: "error", failure: { during: "check", error: toDbError(error) } });
      else set({ status, info, failure });
    }
  },

  async download() {
    const { info, status } = get();
    if (!info || status === "downloading") return;
    set({ status: "downloading", progress: null, failure: null });
    try {
      const done = await api.downloadUpdate((progress) => set({ progress }));
      set({ status: done ? "ready" : "available", progress: null });
    } catch (error) {
      set({ status: "error", progress: null, failure: { during: "download", error: toDbError(error) } });
    }
  },

  async cancel() {
    set({ dialog: false });
    try {
      await api.cancelUpdateDownload();
    } catch (error) {
      useApp.getState().notifyError(error);
    }
  },

  skip() {
    const { info } = get();
    if (!info) return;
    localStorage.setItem(SKIPPED, info.version);
    set({ skipped: info.version, status: "idle", info: null, failure: null, dialog: false });
  },

  async installOnQuit() {
    try {
      await api.saveSession(session());
      await api.installUpdateOnQuit();
    } catch (error) {
      return set({ status: "error", failure: { during: "install", error: toDbError(error) } });
    }
    stopKeepingTabs();
    stopKeeping = useApp.subscribe((s, before) => {
      if (s.tabs !== before.tabs || s.tabId !== before.tabId) void api.saveSession(session()).catch(() => {});
    });
    set({ status: "onQuit", dialog: false });
  },

  async restart() {
    const before = get().status;
    set({ status: "installing", failure: null });
    try {
      // Without the tabs on disk, there is no restart.
      await api.saveSession(session());
      await api.installUpdateAndRestart();
    } catch (failed) {
      const error = toDbError(failed);
      // Closing the password prompt leaves things as they were.
      if (error.kind === "cancelled") {
        set({ status: before === "onQuit" ? "onQuit" : "ready" });
        return useApp.getState().notify(error.message);
      }
      stopKeepingTabs();
      await api.clearSession().catch(() => {});
      set({ status: "error", failure: { during: "install", error } });
    }
  },

  dismiss: () => set((s) => ({ status: s.info ? "available" : "idle", failure: null, dialog: false })),

  async retry() {
    const during = get().failure?.during;
    if (during === "download") return get().download();
    if (during === "install") return get().restart();
    set({ status: "idle", failure: null });
    await get().check(true);
  },
}));
