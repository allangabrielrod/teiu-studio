import { create } from "zustand";
import { clockTime, shortDate } from "../../app/dates";
import { useApp } from "../../app/store";
import { translate } from "../../i18n";
import { api, toDbError, type Backup, type BackupContents, type BackupSchedule, type DbError, type DumpOptions, type DumpSelection, type RestoreSource, type RestoreTarget, type ScheduleSettings } from "../../ipc";
import { nextRun } from "./schedule";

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

/** A table picked in the object tree to be exported alone. */
export interface OnlyTable {
  connectionId: string;
  database: string;
  schema: string;
  name: string;
}

export interface NewDump {
  database: string;
  tables: DumpSelection[];
  options: DumpOptions;
  fileName: string;
}

interface BackupState {
  folder: string;
  /** Newest first. */
  backups: Backup[];
  schedules: BackupSchedule[];
  /** Why this computer cannot back up or restore the connected server. */
  problem: DbError | null;
  running: "backup" | "restore" | "dump" | null;
  /** The connection of what is running. */
  runningOn: string | null;
  startedAt: number;
  picked: Picked | null;
  /** The last backup or restore that failed, on its connection. */
  failure: { connectionId: string; error: DbError } | null;
  /** The connection whose last restore finished. */
  restored: string | null;
  /** The tab of the screen: full backups or the SQL dump. */
  tab: "full" | "dump";
  /** The one table the SQL dump starts with, instead of all of them. */
  only: OnlyTable | null;
  showTab(tab: "full" | "dump"): void;
  dumpTable(only: OnlyTable): void;
  selectAll(): void;
  exportDump(connectionId: string, dump: NewDump): Promise<void>;
  load(): Promise<void>;
  checkTools(connectionId: string): Promise<void>;
  chooseFolder(): Promise<void>;
  backUp(connectionId: string, backup: NewBackup): Promise<void>;
  pick(picked: Picked | null): void;
  /** Picks a backup file, which would replace `database`. */
  chooseFile(connectionId: string, database: string): Promise<void>;
  restore(target: RestoreTarget, encryption: string | null): Promise<void>;
  cancel(): Promise<void>;
  /** `null` turns the schedule of the connection off. */
  saveSchedule(connectionId: string, schedule: ScheduleSettings | null): Promise<void>;
  /** Makes the scheduled backups that are due, one after the other. */
  runDue(now?: number): Promise<void>;
}

export const useBackup = create<BackupState>()((set, get) => {
  const report = (error: unknown) => useApp.getState().notifyError(error);
  const failed = (connectionId: string, error: unknown) => {
    const found = toDbError(error);
    if (found.kind === "cancelled") useApp.getState().notifyError(error);
    else set({ failure: { connectionId, error: found } });
  };
  const start = (running: "backup" | "restore" | "dump", runningOn: string) =>
    set({ running, runningOn, startedAt: performance.now(), failure: null, restored: null });

  let checking = false;
  const runScheduled = async ({ connectionId }: BackupSchedule) => {
    const { connections } = useApp.getState();
    const name = connections.find((c) => c.id === connectionId)?.name ?? "";
    const tell = (message: string) => useApp.getState().notify(message, name);
    // It has a session of its own, so no connection is kept from being closed as idle.
    set({ running: "backup", runningOn: null, startedAt: performance.now() });
    try {
      const backup = await api.runScheduledBackup(connectionId);
      tell(backup.check === "failed" ? "The scheduled backup of {0} failed its check" : "Scheduled backup of {0} saved");
    } catch (error) {
      const { kind } = toDbError(error);
      if (kind === "cancelled") tell("Backup cancelled");
      // Something else is running; it is asked for again at the next check.
      else if (kind !== "busy") tell("The scheduled backup of {0} failed");
    } finally {
      set({ running: null });
      await get().load();
    }
  };

  return {
    folder: "",
    backups: [],
    schedules: [],
    problem: null,
    running: null,
    runningOn: null,
    startedAt: 0,
    picked: null,
    failure: null,
    restored: null,
    tab: "full",
    only: null,
    showTab: (tab) => set({ tab, failure: null }),
    dumpTable: (only) => set({ tab: "dump", only, failure: null }),
    selectAll: () => set({ only: null }),
    async exportDump(connectionId, { database, tables, options, fileName }) {
      if (get().running) return;
      try {
        const file = await api.chooseDumpFile(fileName);
        if (!file || get().running) return;
        start("dump", connectionId);
        await api.exportSqlDump(connectionId, database, tables, options, file);
        useApp.getState().notify("Dump saved");
      } catch (error) {
        failed(connectionId, error);
      } finally {
        if (get().running === "dump") set({ running: null, runningOn: null });
      }
    },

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
    async saveSchedule(connectionId, schedule) {
      try {
        await api.setBackupSchedule(connectionId, schedule);
      } catch (error) {
        report(error);
      }
      await get().load();
    },
    async runDue(now = Date.now()) {
      if (checking || get().running) return;
      checking = true;
      try {
        await get().load();
        for (const schedule of get().schedules) {
          if (!get().running && now >= nextRun(schedule)) await runScheduled(schedule);
        }
      } finally {
        checking = false;
      }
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
  return `${shortDate(milliseconds, language)}, ${clockTime(milliseconds, language)}`;
}
