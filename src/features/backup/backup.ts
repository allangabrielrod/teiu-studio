import { create } from "zustand";
import { useApp } from "../../app/store";
import { translate } from "../../i18n";
import { api, toDbError, type Backup, type BackupContents, type DbError, type RestoreSource, type RestoreTarget } from "../../ipc";

/** What the user picked to restore. */
export interface Picked {
  connectionId: string;
  source: RestoreSource;
  /** The date of the backup or the name of the file. */
  label: string;
  /** The database it would replace. */
  database: string;
  encrypted: boolean;
  /** Unknown for a file. */
  contents?: BackupContents;
}

export interface NewBackup {
  database: string;
  contents: BackupContents;
  compress: boolean;
  encryption: string | null;
}

interface BackupState {
  folder: string;
  /** Newest first. */
  backups: Backup[];
  /** Why this computer cannot back up or restore the connected server. */
  problem: DbError | null;
  running: "backup" | "restore" | null;
  /** The connection of what is running. */
  runningOn: string | null;
  startedAt: number;
  picked: Picked | null;
  /** The last backup or restore that failed, on its connection. */
  failure: { connectionId: string; error: DbError } | null;
  /** The connection whose last restore finished. */
  restored: string | null;
  load(): Promise<void>;
  checkTools(connectionId: string): Promise<void>;
  chooseFolder(): Promise<void>;
  backUp(connectionId: string, backup: NewBackup): Promise<void>;
  pick(picked: Picked | null): void;
  /** Picks a backup file, which would replace `database`. */
  chooseFile(connectionId: string, database: string): Promise<void>;
  restore(target: RestoreTarget, encryption: string | null): Promise<void>;
  cancel(): Promise<void>;
}

export const useBackup = create<BackupState>()((set, get) => {
  const report = (error: unknown) => useApp.getState().notify(toDbError(error).message);
  const failed = (connectionId: string, error: unknown) => {
    const found = toDbError(error);
    if (found.kind === "cancelled") useApp.getState().notify(found.message);
    else set({ failure: { connectionId, error: found } });
  };
  const start = (running: "backup" | "restore", runningOn: string) =>
    set({ running, runningOn, startedAt: performance.now(), failure: null, restored: null });

  return {
    folder: "",
    backups: [],
    problem: null,
    running: null,
    runningOn: null,
    startedAt: 0,
    picked: null,
    failure: null,
    restored: null,

    async load() {
      try {
        set(await api.listBackups());
      } catch (error) {
        report(error);
      }
    },
    async checkTools(connectionId) {
      set({ problem: null });
      try {
        await api.checkBackupTools(connectionId);
      } catch (error) {
        set({ problem: toDbError(error) });
      }
    },
    async chooseFolder() {
      try {
        const folder = await api.chooseBackupFolder();
        if (folder) set({ folder });
      } catch (error) {
        report(error);
      }
    },
    async backUp(connectionId, { database, contents, compress, encryption }) {
      if (get().running) return;
      start("backup", connectionId);
      try {
        await api.backUp(connectionId, database, contents, compress, encryption);
        useApp.getState().notify("Backup saved");
      } catch (error) {
        failed(connectionId, error);
      } finally {
        set({ running: null, runningOn: null });
        // A failed backup is listed too.
        await get().load();
      }
    },
    pick: (picked) => set({ picked, failure: null, restored: null }),
    async chooseFile(connectionId, database) {
      try {
        const file = await api.chooseRestoreFile();
        if (!file) return;
        const { token, name, encrypted } = file;
        get().pick({ connectionId, source: { kind: "file", token }, label: name, database, encrypted });
      } catch (error) {
        report(error);
      }
    },
    async restore(target, encryption) {
      const { picked, running } = get();
      if (!picked || running) return;
      const { connectionId, source } = picked;
      start("restore", connectionId);
      try {
        await api.restoreBackup(connectionId, source, target, encryption);
        set({ picked: null, restored: connectionId });
      } catch (error) {
        failed(connectionId, error);
      } finally {
        set({ running: null, runningOn: null });
        // The tree and the list of databases may have changed.
        useApp.getState().refresh(connectionId);
      }
    },
    async cancel() {
      await api.cancelBackup().catch(report);
    },
  };
});

/** `[database]_restored`, numbered if that database exists. */
export function newDatabaseName(database: string, existing: string[]) {
  const base = `${database}_restored`;
  let name = base;
  for (let number = 2; existing.includes(name); number++) name = `${base}_${number}`;
  return name;
}

export function fileSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let size = bytes / 1024;
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit++;
  }
  return `${Math.round(size)} ${units[unit]}`;
}

export const contentsNames: Record<BackupContents, string> = {
  full: "Schema and data",
  schema: "Schema only",
  data: "Data only",
};

export function when(language: Parameters<typeof translate>[0], milliseconds: number) {
  return new Date(milliseconds).toLocaleString(language, { dateStyle: "medium", timeStyle: "short" });
}
