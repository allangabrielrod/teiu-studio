import { create } from "zustand";
import { api, toDbError, type DbError, type Profile, type TableColumns } from "../ipc";
import { translate, type Language } from "../i18n";
import { applyEvent, startRun, type Run } from "../features/results/run";
import { useTables, type OpenTable } from "../features/table/store";

export const ROW_LIMIT = 1000;

export type ToolName =
  | "workspace" | "saved" | "history" | "plan" | "profiler"
  | "diagram" | "transfer" | "backup" | "mcp" | "settings";
export type Screen = { name: ToolName } | { name: "form"; id: string | null } | { name: "table"; table: OpenTable };
export interface Tab { id: number; label: string; sql: string }

const stored = (key: string, fallback: string) => localStorage.getItem(key) ?? fallback;

interface State {
  loaded: boolean;
  connections: Profile[];
  screen: Screen;
  activeId: string | null;
  connected: Record<string, boolean>;
  connecting: string | null;
  connectError: DbError | null;
  writable: Record<string, boolean>;
  completion: Record<string, TableColumns[]>;
  /** The database picked for a connection, when not the one it was saved with. */
  databases: Record<string, string>;
  /** Bumped to make the tree forget what it loaded for a connection. */
  treeVersion: Record<string, number>;
  tabs: Tab[];
  tabId: number;
  runs: Record<number, Run>;
  deleting: string | null;
  theme: string;
  language: Language;
  toast: string;

  load(): Promise<void>;
  show(screen: Screen): void;
  setTheme(theme: string): void;
  setLanguage(language: Language): void;
  notify(message: string): void;
  open(id: string): Promise<void>;
  useDatabase(database: string): Promise<void>;
  /** Shows a table, first switching to its database if needed. */
  openTable(table: OpenTable): Promise<void>;
  close(id: string): Promise<void>;
  refresh(id: string): void;
  saved(profile: Profile): Promise<void>;
  duplicate(id: string): Promise<void>;
  askDelete(id: string | null): void;
  remove(id: string): Promise<void>;
  newTab(): void;
  closeTab(id: number): void;
  pickTab(id: number): void;
  setSql(tabId: number, sql: string): void;
  run(sql: string, confirmed?: boolean): Promise<void>;
  decline(): void;
  cancel(): Promise<void>;
  setWritable(writable: boolean): Promise<void>;
}

let seq = 0;
let tabSeq = 1;
let toastTimer: ReturnType<typeof setTimeout>;

const without = <T,>(record: Record<string, T>, key: string) => {
  const { [key]: _, ...rest } = record;
  return rest;
};

export const useApp = create<State>()((set, get) => {
  const report = (error: unknown) => get().notify(toDbError(error).message);

  const updateRun = (tabId: number, number: number, change: (run: Run) => Run) =>
    set((s) => {
      const run = s.runs[tabId];
      return run?.seq === number ? { runs: { ...s.runs, [tabId]: change(run) } } : {};
    });

  /** Forgets everything tied to a connection's live session. */
  const dropSession = (id: string) =>
    set((s) => ({
      connected: without(s.connected, id),
      writable: without(s.writable, id),
      completion: without(s.completion, id),
      treeVersion: { ...s.treeVersion, [id]: (s.treeVersion[id] ?? 0) + 1 },
      runs: Object.fromEntries(Object.entries(s.runs).filter(([, r]) => r.connectionId !== id)),
      connectError: s.activeId === id ? null : s.connectError,
    }));

  const loadCompletion = (id: string) =>
    api.completion(id).then((tables) => set((s) => ({ completion: { ...s.completion, [id]: tables } })), report);

  return {
    loaded: false,
    connections: [],
    screen: { name: "workspace" },
    activeId: null,
    connected: {},
    connecting: null,
    connectError: null,
    writable: {},
    completion: {},
    databases: {},
    treeVersion: {},
    tabs: [{ id: 1, label: "query_1.sql", sql: "" }],
    tabId: 1,
    runs: {},
    deleting: null,
    theme: stored("teiu-theme", "teiu"),
    language: stored("teiu-language", "en-US") as Language,
    toast: "",

    async load() {
      try {
        set({ connections: await api.listConnections(), loaded: true });
      } catch (error) {
        set({ loaded: true });
        report(error);
      }
    },
    show: (screen) => set({ screen }),
    setTheme(theme) {
      localStorage.setItem("teiu-theme", theme);
      set({ theme });
    },
    setLanguage(language) {
      localStorage.setItem("teiu-language", language);
      document.documentElement.lang = language;
      set({ language });
    },
    notify(message) {
      clearTimeout(toastTimer);
      set({ toast: translate(get().language, message) });
      toastTimer = setTimeout(() => set({ toast: "" }), 4000);
    },

    async open(id) {
      set({ activeId: id, screen: { name: "workspace" }, connectError: null });
      if (get().connected[id] || get().connecting === id) return;
      set({ connecting: id });
      try {
        await api.connect(id, get().databases[id] ?? null);
        set((s) => ({ connected: { ...s.connected, [id]: true } }));
        void loadCompletion(id);
      } catch (error) {
        // The picked database may be gone: the next try uses the saved one.
        set((s) => ({ databases: without(s.databases, id) }));
        if (get().activeId === id) set({ connectError: toDbError(error) });
      } finally {
        if (get().connecting === id) set({ connecting: null });
      }
    },
    async useDatabase(database) {
      const { activeId: id, connected, runs } = get();
      if (!id || !connected[id]) return;
      if (Object.values(runs).some((r) => r.connectionId === id && r.status === "running")) {
        get().notify("A query is already running");
        return;
      }
      // Nothing may run on the old session while the new one opens.
      set((s) => ({ connected: without(s.connected, id), connecting: id }));
      try {
        await api.connect(id, database);
        // The new session starts read-only again where that applies.
        set((s) => ({
          connected: { ...s.connected, [id]: true },
          databases: { ...s.databases, [id]: database },
          writable: without(s.writable, id),
          completion: without(s.completion, id),
          runs: Object.fromEntries(Object.entries(s.runs).filter(([, r]) => r.connectionId !== id)),
        }));
        void loadCompletion(id);
      } catch (error) {
        // The previous session is still open.
        set((s) => ({ connected: { ...s.connected, [id]: true } }));
        report(error);
      } finally {
        if (get().connecting === id) set({ connecting: null });
      }
    },
    async openTable(table) {
      const id = table.connectionId;
      // Connecting keeps the current screen's place in the tree, then picks the database.
      await get().open(id);
      const current = () => get().databases[id] ?? get().connections.find((c) => c.id === id)?.database;
      if (get().activeId !== id || !get().connected[id]) return;
      if (current() !== table.database) await get().useDatabase(table.database);
      if (get().activeId === id && current() === table.database) set({ screen: { name: "table", table } });
    },
    async close(id) {
      await api.disconnect(id).catch(report);
      dropSession(id);
    },
    refresh(id) {
      set((s) => ({ treeVersion: { ...s.treeVersion, [id]: (s.treeVersion[id] ?? 0) + 1 } }));
      void loadCompletion(id);
    },
    async saved(profile) {
      // Saving closes the old session on the Rust side.
      dropSession(profile.id);
      // It may point at another server now, where the pending edits do not belong.
      useTables.getState().forget(profile.id);
      set((s) => ({ databases: without(s.databases, profile.id) }));
      await get().load();
      await get().open(profile.id);
    },
    async duplicate(id) {
      await api.duplicateConnection(id).then(() => get().load(), report);
    },
    askDelete: (id) => set({ deleting: id }),
    async remove(id) {
      try {
        await api.deleteConnection(id);
        dropSession(id);
        useTables.getState().forget(id);
        set((s) => ({
          deleting: null,
          activeId: s.activeId === id ? null : s.activeId,
          screen: { name: "workspace" },
        }));
        await get().load();
      } catch (error) {
        report(error);
      }
    },

    newTab() {
      const id = ++tabSeq;
      set((s) => ({ tabs: [...s.tabs, { id, label: `query_${id}.sql`, sql: "" }], tabId: id }));
    },
    closeTab(id) {
      set((s) => {
        if (s.tabs.length === 1 || s.runs[id]?.status === "running") return {};
        const index = s.tabs.findIndex((t) => t.id === id);
        const tabs = s.tabs.filter((t) => t.id !== id);
        return { tabs, tabId: s.tabId === id ? tabs[Math.max(0, index - 1)].id : s.tabId };
      });
    },
    pickTab: (tabId) => set({ tabId }),
    setSql: (tabId, sql) => set((s) => ({ tabs: s.tabs.map((t) => (t.id === tabId ? { ...t, sql } : t)) })),

    async run(sql, confirmed = false) {
      const { activeId: id, tabId, connected, runs } = get();
      if (!id || !connected[id] || !sql.trim()) return;
      if (Object.values(runs).some((r) => r.connectionId === id && r.status === "running")) {
        get().notify("A query is already running");
        return;
      }
      const number = ++seq;
      set((s) => ({ runs: { ...s.runs, [tabId]: startRun(number, id, sql, performance.now()) } }));
      const finish = (change: Partial<Run>) =>
        updateRun(tabId, number, (run) => ({ ...run, ...change, elapsedMs: performance.now() - run.startedAt }));
      try {
        const outcome = await api.runQuery(id, sql, ROW_LIMIT, confirmed, (event) =>
          updateRun(tabId, number, (run) => applyEvent(run, event)),
        );
        if (outcome.status === "needsConfirmation") finish({ status: "confirm", risks: outcome.risks });
        else finish({ status: "done" });
      } catch (error) {
        finish({ status: "failed", error: toDbError(error) });
      }
    },
    decline() {
      const { tabId, runs } = get();
      if (runs[tabId]) updateRun(tabId, runs[tabId].seq, (run) => ({ ...run, status: "declined" }));
    },
    async cancel() {
      const run = get().runs[get().tabId];
      if (run?.status === "running") await api.cancelQuery(run.connectionId).catch(report);
    },
    async setWritable(writable) {
      const id = get().activeId;
      if (!id) return;
      try {
        await api.setWritable(id, writable);
        set((s) => ({ writable: { ...s.writable, [id]: writable }, runs: without(s.runs, String(get().tabId)) }));
      } catch (error) {
        report(error);
      }
    },
  };
});

export const useActive = () => useApp((s) => s.connections.find((c) => c.id === s.activeId) ?? null);

/** The database the editor runs on. */
export const useDatabaseName = () =>
  useApp((s) => (s.activeId && s.databases[s.activeId]) || s.connections.find((c) => c.id === s.activeId)?.database || "");

export function useT() {
  const language = useApp((s) => s.language);
  return (key: string, ...args: (string | number)[]) => translate(language, key, ...args);
}
