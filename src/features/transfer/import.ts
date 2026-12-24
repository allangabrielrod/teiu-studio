import { create } from "zustand";
import { useApp } from "../../app/store";
import { api, toDbError, type DbError, type ImportTarget, type PickedFile, type Risk } from "../../ipc";

export interface PendingImport {
  connectionId: string;
  target: ImportTarget | null;
  risks: Risk[];
  /** Destructive statements left out of `risks`. */
  more: number;
  sql: string;
  /** Some statements stay done if the import fails after them. */
  irreversible: boolean;
}

/** What the last import did. `file` is its name. */
export type ImportResult = { file: string } & (
  | { rows: number; statements: number; format: PickedFile["format"] }
  | { error: DbError }
);

interface ImportState {
  file: PickedFile | null;
  running: boolean;
  startedAt: number;
  /** A script waiting for its destructive statements to be confirmed. */
  pending: PendingImport | null;
  result: ImportResult | null;
  pick(file: PickedFile): void;
  choose(): Promise<void>;
  start(connectionId: string, target: ImportTarget | null, confirmed?: boolean): Promise<void>;
  decline(): void;
  cancel(): Promise<void>;
}

export const useImport = create<ImportState>()((set, get) => {
  const report = (error: unknown) => useApp.getState().notifyError(error);

  return {
    file: null,
    running: false,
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
    async start(connectionId, target, confirmed = false) {
      const { file, running } = get();
      if (!file || running) return;
      set({ running: true, startedAt: performance.now(), pending: null, result: null });
      try {
        const outcome = await api.importFile(connectionId, file.token, target, confirmed);
        if (outcome.status === "needsConfirmation") {
          const { risks, more, sql, irreversible } = outcome;
          set({ pending: { connectionId, target, risks, more, sql, irreversible } });
        } else {
          const { rows, statements } = outcome;
          // The file is let go, so it cannot be imported twice by mistake.
          set({ file: null, result: { file: file.name, format: file.format, rows, statements } });
          // A script may have created or removed tables.
          useApp.getState().refresh(connectionId);
        }
      } catch (error) {
        const failure = toDbError(error);
        set({ result: { file: file.name, error: failure } });
        if (failure.partial) {
          // Importing it again would repeat what stayed.
          set({ file: null });
          useApp.getState().refresh(connectionId);
        }
      } finally {
        set({ running: false });
      }
    },
    decline: () => set({ pending: null }),
    async cancel() {
      await api.cancelImport().catch(report);
    },
  };
});
