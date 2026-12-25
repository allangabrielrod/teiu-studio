import { create } from "zustand";
import { useApp } from "../../app/store";
import { api, toDbError, type DbError, type PickedFile } from "../../ipc";

/** Keys of the file that exist, waiting for their replacement to be confirmed. */
export interface PendingKeys {
  connectionId: string;
  existing: number;
  names: string[];
}

export type KeyResult = { file: string } & ({ keys: number } | { error: DbError });

interface KeyTransferState {
  file: PickedFile | null;
  running: "export" | "import" | null;
  /** 0 while the save dialog is open. */
  startedAt: number;
  pending: PendingKeys | null;
  result: KeyResult | null;
  pick(file: PickedFile): void;
  choose(): Promise<void>;
  exportKeys(connectionId: string, pattern: string): Promise<void>;
  importKeys(connectionId: string, confirmed?: boolean): Promise<void>;
  decline(): void;
  cancel(): Promise<void>;
}

export const useKeyTransfer = create<KeyTransferState>()((set, get) => {
  const report = (error: unknown) => useApp.getState().notifyError(error);

  return {
    file: null,
    running: null,
    startedAt: 0,
    pending: null,
    result: null,

    pick(file) {
      if (!get().running) set({ file, pending: null, result: null });
    },
    async choose() {
      try {
        const file = await api.chooseImportFile();
        if (file) get().pick(file);
      } catch (error) {
        report(error);
      }
    },
    async exportKeys(connectionId, pattern) {
      if (get().running) return;
      set({ running: "export", startedAt: 0 });
      try {
        const done = await api.exportKeys(connectionId, pattern, () => set({ startedAt: performance.now() }));
        if (!done) return;
        const { notify } = useApp.getState();
        if (done.skipped) notify("Exported {0} keys to {1}; {2} of a type that is not exported were left out", done.keys, done.path, done.skipped);
        else notify("Exported {0} keys to {1}", done.keys, done.path);
      } catch (error) {
        report(error);
      } finally {
        set({ running: null });
      }
    },
    async importKeys(connectionId, confirmed = false) {
      const { file, running } = get();
      if (!file || running) return;
      set({ running: "import", startedAt: performance.now(), pending: null, result: null });
      try {
        const outcome = await api.importKeys(connectionId, file.token, confirmed);
        if (outcome.status === "needsConfirmation") {
          set({ pending: { connectionId, existing: outcome.existing, names: outcome.names } });
        } else {
          set({ file: null, result: { file: file.name, keys: outcome.keys } });
          useApp.getState().refresh(connectionId);
        }
      } catch (error) {
        const failure = toDbError(error);
        set({ result: { file: file.name, error: failure } });
        if (failure.partial) useApp.getState().refresh(connectionId);
      } finally {
        set({ running: null });
      }
    },
    decline: () => set({ pending: null }),
    async cancel() {
      const stop = get().running === "export" ? api.cancelExport : api.cancelImport;
      await stop().catch(report);
    },
  };
});
