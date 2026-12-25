/** The Linux desktop setup: asked about once, then changed in Settings. */
import { create } from "zustand";
import { isLinux } from "../../app/platform";
import { api, toDbError, type DbError, type IntegrationChoices, type SystemIntegration } from "../../ipc";

/** Set once the first run screen was answered, either way. */
export const ANSWERED = "teiu-integration-answered";

interface State {
  /** `null` where there is nothing to set up. */
  status: SystemIntegration | null;
  /** The first run screen is up. */
  asking: boolean;
  busy: boolean;
  error: DbError | null;
  load(): Promise<void>;
  apply(choices: IntegrationChoices): Promise<void>;
  /** "Not now": nothing on the system changes. */
  dismiss(): void;
}

export const useIntegration = create<State>()((set, get) => ({
  status: null,
  asking: false,
  busy: false,
  error: null,
  async load() {
    if (!isLinux) return;
    try {
      const status = await api.systemIntegration();
      set({ status, asking: status !== null && !localStorage.getItem(ANSWERED) });
    } catch (e) {
      // The app works without it; Settings leaves the section out.
      console.warn("system integration:", toDbError(e).message);
    }
  },
  async apply(choices) {
    set({ busy: true, error: null });
    try {
      const status = await api.applySystemIntegration(choices);
      set({ status, busy: false });
      if (get().asking) get().dismiss();
    } catch (e) {
      set({ busy: false, error: toDbError(e) });
    }
  },
  dismiss() {
    localStorage.setItem(ANSWERED, "1");
    set({ asking: false, error: null });
  },
}));
