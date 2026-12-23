import { create } from "zustand";
import { useApp } from "../../app/store";
import { translate } from "../../i18n";
import { api, toDbError, type ExportOptions, type ExportSource } from "../../ipc";
import type { Run } from "../results/run";

/** A result can be exported once it has finished and has columns. */
export const canExport = (run: Run | undefined): run is Run & { columns: string[] } =>
  run?.status === "done" && run.columns !== null;

/** What the file would be missing, said before exporting. Keys and arguments for `t()`. */
export function resultWarnings(run: Run): [string, ...number[]][] {
  const warnings: [string, ...number[]][] = [];
  if (run.truncated) {
    warnings.push([
      "Only the first {0} rows of this result were kept, and the file will hold only those. The query is not run again. To export a whole table, choose it as the source.",
      run.rows.length,
    ]);
  }
  if (run.clipped) warnings.push(["Some values were longer than 10,000 characters and were cut. The file will hold them cut."]);
  return warnings;
}

interface ExportState {
  /** `choosing` while the save dialog is open. */
  phase: "idle" | "choosing" | "writing";
  startedAt: number;
  start(connectionId: string, source: ExportSource, options: ExportOptions): Promise<void>;
  cancel(): Promise<void>;
}

export const useExport = create<ExportState>()((set, get) => ({
  phase: "idle",
  startedAt: 0,

  async start(connectionId, source, options) {
    if (get().phase !== "idle") return;
    const { notify } = useApp.getState();
    set({ phase: "choosing" });
    try {
      const done = await api.exportData(connectionId, source, options, () =>
        set({ phase: "writing", startedAt: performance.now() }),
      );
      if (done) notify(translate(useApp.getState().language, "Exported {0} rows to {1}", done.rows, done.path));
    } catch (error) {
      notify(toDbError(error).message);
    } finally {
      set({ phase: "idle" });
    }
  },
  async cancel() {
    await api.cancelExport().catch((error) => useApp.getState().notify(toDbError(error).message));
  },
}));
