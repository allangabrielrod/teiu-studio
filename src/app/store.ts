import { create } from "zustand";
import { api, toDbError, type DbError, type HostKey, type OpenedFile, type Profile, type Risk, type ServerInfo, type SavedQuery, type TableColumns } from "../ipc";
import { translate, type Language } from "../i18n";
import { applyEvent, startRun, type Run } from "../features/results/run";
import { useTables, type OpenTable } from "../features/table/store";
import { useUsers } from "../features/users/store";
import { useObjects } from "../features/objects/store";
import { usePreferences } from "../features/settings/preferences";
import { forgetUsed, markUsed } from "../features/home/lastUsed";
import { readDatabases, useTreeMemory, writeDatabases } from "../features/tree/memory";
import { loadArt } from "../theme";
import { parseFind } from "../features/documents/find";
import { useDocuments } from "../features/documents/store";
import { engineOf } from "./engines";
import { serverWarning } from "./server";

export type ToolName =
  | "workspace" | "saved" | "history" | "plan" | "profiler"
  | "diagram" | "transfer" | "backup" | "mcp" | "settings" | "users";
export type Screen = { name: "home" } | { name: ToolName } | { name: "form"; id: string | null } | { name: "table"; table: OpenTable };
/** `savedId` links the tab to the saved query it was opened from or saved as; `file` is the path it was read from. */
export interface Tab { id: number; label: string; sql: string; savedId?: string; file?: string }
/** The last EXPLAIN ANALYZE of a tab. */
export interface Explain {
  seq: number;
  connectionId: string;
  sql: string;
  status: "running" | "done" | "failed" | "confirm" | "declined";
  startedAt: number;
  plan?: unknown;
  error?: DbError;
  risks?: Risk[];
}

const stored = (key: string, fallback: string) => localStorage.getItem(key) ?? fallback;

interface State {
  loaded: boolean;
  connections: Profile[];
  screen: Screen;
  activeId: string | null;
  connected: Record<string, boolean>;
  connecting: string | null;
  /** The server each open session is on. */
  servers: Record<string, ServerInfo>;
  connectError: DbError | null;
  writable: Record<string, boolean>;
  completion: Record<string, TableColumns[]>;
  /** The database picked for a connection, when not the one it was saved with. */
  databases: Record<string, string>;
  /** Bumped to make the tree forget what it loaded for a connection. */
  treeVersion: Record<string, number>;
  /** A key-value connection shows the command console instead of its keys. */
  keyConsole: boolean;
  showKeyConsole(open: boolean): void;
  tabs: Tab[];
  tabId: number;
  runs: Record<number, Run>;
  plans: Record<number, Explain>;
  /** The text selected in the editor, empty when nothing is. */
  selection: string;
  deleting: string | null;
  /** Bumped when the history on disk changes. */
  historyVersion: number;
  /** The tab the save dialog is open for. */
  saving: number | null;
  /** Whether the command search is open. */
  searching: boolean;
  /** Bumped when the saved queries on disk change. */
  savedVersion: number;
  theme: string;
  language: Language;
  toast: string;

  load(): Promise<void>;
  show(screen: Screen): void;
  setSearching(searching: boolean): void;
  setTheme(theme: string): void;
  setLanguage(language: Language): void;
  /** Shows `message` translated, with `args` in its placeholders. */
  notify(message: string, ...args: (string | number)[]): void;
  notifyError(error: unknown): void;
  open(id: string): Promise<void>;
  useDatabase(database: string): Promise<void>;
  /** Records a confirmed SSH host key and connects again. */
  trustHostKey(id: string, hostKey: HostKey): Promise<void>;
  /** Connects and switches to the database. Tells whether it is now the current one. */
  openOn(connectionId: string, database: string): Promise<boolean>;
  /** Shows a table, first switching to its database if needed. */
  openTable(table: OpenTable): Promise<void>;
  close(id: string): Promise<void>;
  /** Closes an unused connection, unless that would lose work. Results stay. */
  disconnectIdle(id: string): Promise<void>;
  refresh(id: string): void;
  saved(profile: Profile): Promise<void>;
  duplicate(id: string): Promise<void>;
  askDelete(id: string | null): void;
  remove(id: string): Promise<void>;
  newTab(): void;
  /** Loads each file into its own tab and tells why the others did not open. Runs nothing. */
  openFiles(files: OpenedFile[]): void;
  /** Loads a query into a new tab, on its connection if it still exists. Does not run it. */
  openQuery(sql: string, connectionId: string): Promise<void>;
  clearHistory(): Promise<void>;
  /** A script may have been sent to the server: the history is read again. */
  historyChanged(): void;
  /** The saved queries on disk changed: they are read again. */
  savedChanged(): void;
  /** Opens the save dialog for the current tab, or closes it. */
  askSave(open: boolean): void;
  saveTab(query: SavedQuery): Promise<void>;
  /** Shows the saved query's tab, or loads it into a new one, on its connection. */
  openSaved(query: SavedQuery): Promise<void>;
  setFavorite(query: SavedQuery, favorite: boolean): Promise<void>;
  /** Tells whether the folder was stored. */
  createFolder(name: string): Promise<boolean>;
  /** Also renames the tabs of the query. Tells whether it was stored. */
  renameSaved(query: SavedQuery, name: string): Promise<boolean>;
  /** Its tabs keep their text, linked to no saved query. */
  deleteSaved(id: string): Promise<void>;
  /** Tells whether the folder was renamed. */
  renameFolder(from: string, to: string): Promise<boolean>;
  deleteFolder(name: string): Promise<void>;
  closeTab(id: number): void;
  pickTab(id: number): void;
  setSql(tabId: number, sql: string): void;
  run(sql: string, confirmed?: boolean): Promise<void>;
  decline(): void;
  cancel(): Promise<void>;
  setSelection(selection: string): void;
  explain(sql: string, confirmed?: boolean): Promise<void>;
  declineExplain(): void;
  cancelExplain(): Promise<void>;
  copyToEditor(sql: string): void;
  setWritable(writable: boolean): Promise<void>;
}

let seq = 0;
let tabSeq = 1;
let toastTimer: ReturnType<typeof setTimeout>;

const without = <T,>(record: Record<string, T>, key: string) => {
  const { [key]: _, ...rest } = record;
  return rest;
};

/** The editor's session runs one statement at a time, whatever asked for it. */
const busy = (s: State, connectionId: string) =>
  [...Object.values(s.runs), ...Object.values(s.plans)].some((r) => r.connectionId === connectionId && r.status === "running");

const otherConnections = <T extends { connectionId: string }>(record: Record<number, T>, id: string) =>
  Object.fromEntries(Object.entries(record).filter(([, r]) => r.connectionId !== id));

let themeRequest = 0;

export const useApp = create<State>()((set, get) => {
  const report = (error: unknown) => get().notifyError(error);

  const updateRun = (tabId: number, number: number, change: (run: Run) => Run) =>
    set((s) => {
      const run = s.runs[tabId];
      return run?.seq === number ? { runs: { ...s.runs, [tabId]: change(run) } } : {};
    });

  /** Forgets everything tied to a connection's live session. */
  const dropSession = (id: string) =>
    set((s) => ({
      connected: without(s.connected, id),
      servers: without(s.servers, id),
      writable: without(s.writable, id),
      completion: without(s.completion, id),
      treeVersion: { ...s.treeVersion, [id]: (s.treeVersion[id] ?? 0) + 1 },
      runs: otherConnections(s.runs, id),
      plans: otherConnections(s.plans, id),
      connectError: s.activeId === id ? null : s.connectError,
    }));

  /** Keeps what the new session said of its server, and warns of an unsupported one. */
  const opened = (id: string, server: ServerInfo | null | undefined) => {
    set((s) => ({ servers: server ? { ...s.servers, [id]: server } : without(s.servers, id) }));
    const warning = serverWarning(server);
    if (warning) get().notify(...warning);
  };

  const savedChanged = () => set((s) => ({ savedVersion: s.savedVersion + 1 }));

  /** A MongoDB find opens in the documents screen, not in an editor tab. */
  const openFind = async (text: string, connectionId: string, savedId?: string) => {
    const find = parseFind(text);
    const profile = get().connections.find((c) => c.id === connectionId);
    if (!find || !profile || !engineOf(profile).documents) return false;
    const { database, name, query } = find;
    useDocuments.getState().select({ connectionId, database, name, view: false, query, pending: true, savedId });
    await get().open(connectionId);
    return true;
  };

  const loadCompletion = (id: string) =>
    api.completion(id).then((tables) => set((s) => ({ completion: { ...s.completion, [id]: tables } })), report);

  return {
    loaded: false,
    connections: [],
    screen: { name: "home" },
    activeId: null,
    connected: {},
    connecting: null,
    servers: {},
    connectError: null,
    writable: {},
    completion: {},
    databases: readDatabases(),
    treeVersion: {},
    keyConsole: false,
    showKeyConsole: (keyConsole) => set({ keyConsole }),
    tabs: [{ id: 1, label: "query_1.sql", sql: "" }],
    tabId: 1,
    runs: {},
    plans: {},
    selection: "",
    deleting: null,
    historyVersion: 0,
    saving: null,
    searching: false,
    savedVersion: 0,
    theme: stored("teiu-theme", "teiu"),
    language: stored("teiu-language", "en-US") as Language,
    toast: "",

    async load() {
      // Before anything is shown, so no tab is typed into and then replaced. Only at the
      // start: this also runs when the connections change.
      try {
        const session = get().loaded ? null : await api.takeSession();
        if (session?.tabs.length) {
          tabSeq = Math.max(...session.tabs.map((t) => t.id), tabSeq);
          set((s) => {
            // Files the system opened meanwhile stay, after the tabs that come back.
            const opened = s.tabs.filter((t) => t.file && !session.tabs.some((kept) => kept.file === t.file));
            const added = opened.map((t) => ({ ...t, id: ++tabSeq }));
            return { tabs: [...session.tabs, ...added], tabId: added[added.length - 1]?.id ?? session.tabId };
          });
        }
      } catch {
        // Nothing was kept, or it could not be read: the editor starts empty.
      }
      try {
        set({ connections: await api.listConnections(), loaded: true });
      } catch (error) {
        set({ loaded: true });
        report(error);
      }
    },
    show: (screen) => set({ screen }),
    setSearching: (searching) => set({ searching }),
    setTheme(theme) {
      const request = ++themeRequest;
      // Switching before the art arrives would leave the mascot blank for a moment.
      void loadArt(theme).then(() => {
        if (request !== themeRequest) return;
        localStorage.setItem("teiu-theme", theme);
        set({ theme });
      });
    },
    setLanguage(language) {
      localStorage.setItem("teiu-language", language);
      document.documentElement.lang = language;
      set({ language });
    },
    notify(message, ...args) {
      clearTimeout(toastTimer);
      set({ toast: translate(get().language, message, ...args) });
      toastTimer = setTimeout(() => set({ toast: "" }), 4000);
    },
    notifyError(error) {
      const { message, args = [] } = toDbError(error);
      get().notify(message, ...args);
    },

    async open(id) {
      // Another connection is shown with its editor, not the object left on screen.
      if (get().activeId !== id) useObjects.getState().deselect();
      set({ activeId: id, screen: { name: "workspace" }, connectError: null });
      if (get().connected[id]) markUsed(id);
      if (get().connected[id] || get().connecting === id) return;
      set({ connecting: id });
      const picked = get().databases[id];
      try {
        let server;
        try {
          server = await api.connect(id, picked ?? null);
        } catch (error) {
          if (!picked) throw error;
          // The picked database may be gone. It is forgotten only if the saved one opens,
          // so that a server that is down does not lose it.
          server = await api.connect(id, null);
          set((s) => ({ databases: without(s.databases, id) }));
          get().notify("Could not open {0}. Opened the default database.", picked);
        }
        set((s) => ({ connected: { ...s.connected, [id]: true } }));
        markUsed(id);
        opened(id, server);
        void loadCompletion(id);
      } catch (error) {
        if (get().activeId === id) set({ connectError: toDbError(error) });
      } finally {
        if (get().connecting === id) set({ connecting: null });
      }
    },
    async useDatabase(database) {
      const { activeId: id, connected } = get();
      if (!id || !connected[id]) return;
      if (busy(get(), id)) {
        get().notify("A query is already running");
        return;
      }
      // Nothing may run on the old session while the new one opens.
      set((s) => ({ connected: without(s.connected, id), connecting: id }));
      try {
        const server = await api.connect(id, database);
        // The new session starts read-only again where that applies.
        set((s) => ({
          connected: { ...s.connected, [id]: true },
          databases: { ...s.databases, [id]: database },
          writable: without(s.writable, id),
          completion: without(s.completion, id),
          runs: otherConnections(s.runs, id),
          plans: otherConnections(s.plans, id),
        }));
        opened(id, server);
        void loadCompletion(id);
      } catch (error) {
        // The previous session is still open.
        set((s) => ({ connected: { ...s.connected, [id]: true } }));
        report(error);
      } finally {
        if (get().connecting === id) set({ connecting: null });
      }
    },
    async trustHostKey(id, hostKey) {
      try {
        await api.trustHostKey(hostKey);
      } catch (error) {
        report(error);
        return;
      }
      await get().close(id);
      await get().open(id);
    },
    async openOn(id, database) {
      // Connecting keeps the current screen's place in the tree, then picks the database.
      await get().open(id);
      const current = () => get().databases[id] ?? get().connections.find((c) => c.id === id)?.database;
      if (get().activeId !== id || !get().connected[id]) return false;
      if (current() !== database) await get().useDatabase(database);
      return get().activeId === id && current() === database;
    },
    async openTable(table) {
      if (await get().openOn(table.connectionId, table.database)) set({ screen: { name: "table", table } });
    },
    async close(id) {
      await api.disconnect(id).catch(report);
      dropSession(id);
    },
    async disconnectIdle(id) {
      const closed = await api.disconnectIfIdle(id).catch(() => false);
      if (!closed) return;
      set((s) => ({
        connected: without(s.connected, id),
        servers: without(s.servers, id),
        writable: without(s.writable, id),
        completion: without(s.completion, id),
        treeVersion: { ...s.treeVersion, [id]: (s.treeVersion[id] ?? 0) + 1 },
      }));
      const name = get().connections.find((c) => c.id === id)?.name ?? id;
      get().notify("{0} was disconnected after being idle", name);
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
      useUsers.getState().forget(profile.id);
      useObjects.getState().forget(profile.id);
      set((s) => ({ databases: without(s.databases, profile.id) }));
      await get().load();
      await get().open(profile.id);
    },
    async duplicate(id) {
      const { connections, language } = get();
      const name = translate(language, "{0} copy", connections.find((c) => c.id === id)!.name);
      await api.duplicateConnection(id, name).then(() => get().load(), report);
    },
    askDelete: (id) => set({ deleting: id }),
    async remove(id) {
      try {
        await api.deleteConnection(id);
        dropSession(id);
        useTables.getState().forget(id);
        useUsers.getState().forget(id);
        useObjects.getState().forget(id);
        useTreeMemory.getState().forget(id);
        forgetUsed(id);
        set((s) => ({
          databases: without(s.databases, id),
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
      useObjects.getState().deselect();
      set((s) => ({ tabs: [...s.tabs, { id, label: `query_${id}.sql`, sql: "" }], tabId: id, selection: "", keyConsole: true }));
    },
    openFiles(files) {
      for (const file of files) {
        if (file.status === "refused") report(file.error);
        else {
          // The tab that already shows the file as it is now is picked instead of repeated.
          const shown = get().tabs.find((t) => t.file === file.path && t.sql === file.text);
          if (shown) get().pickTab(shown.id);
          else {
            const id = ++tabSeq;
            set((s) => ({ tabs: [...s.tabs, { id, label: file.name, sql: file.text, file: file.path }], tabId: id }));
          }
        }
      }
      if (!files.some((file) => file.status === "opened")) return;
      // An object tab would stay over the query tabs.
      useObjects.getState().deselect();
      const { activeId, connections, screen } = get();
      // A MongoDB connection has no editor to show the tab in.
      const hidden = engineOf(connections.find((c) => c.id === activeId)).documents;
      set({ selection: "", keyConsole: true, ...(hidden && { activeId: null, connectError: null }) });
      // Leaving the form would lose what was typed in it.
      if (screen.name === "form") get().notify("Opened in a new tab");
      else set({ screen: { name: "workspace" } });
    },
    async openQuery(sql, connectionId) {
      if (await openFind(sql, connectionId)) return;
      get().newTab();
      get().setSql(get().tabId, sql);
      if (get().connections.some((c) => c.id === connectionId)) await get().open(connectionId);
      else set({ screen: { name: "workspace" } });
    },
    async clearHistory() {
      try {
        await api.clearHistory();
        get().historyChanged();
      } catch (error) {
        report(error);
      }
    },
    historyChanged: () => set((s) => ({ historyVersion: s.historyVersion + 1 })),
    savedChanged,
    askSave(open) {
      if (!open) return set({ saving: null });
      // An object tab hides the editor: there is nothing on screen to save.
      if (useObjects.getState().activeId) return;
      const { tabs, tabId } = get();
      if (tabs.find((t) => t.id === tabId)?.sql.trim()) set({ saving: tabId });
      else get().notify("Write a query before saving");
    },
    async saveTab(query) {
      const tabId = get().saving;
      try {
        const { id, name } = await api.saveQuery(query);
        set((s) => ({
          saving: null,
          tabs: s.tabs.map((t) => (t.id === tabId ? { ...t, label: name, savedId: id } : t)),
        }));
        savedChanged();
        get().notify("Query saved");
      } catch (error) {
        report(error);
      }
    },
    async openSaved(query) {
      if (await openFind(query.sql, query.connectionId, query.id)) return;
      set({ keyConsole: true });
      const tab = get().tabs.find((t) => t.savedId === query.id);
      if (tab) get().pickTab(tab.id);
      else {
        get().newTab();
        set((s) => ({
          tabs: s.tabs.map((t) => (t.id === s.tabId ? { ...t, label: query.name, sql: query.sql, savedId: query.id } : t)),
        }));
      }
      if (get().connections.some((c) => c.id === query.connectionId)) await get().open(query.connectionId);
      else set({ screen: { name: "workspace" } });
    },
    async setFavorite(query, favorite) {
      try {
        await api.saveQuery({ ...query, favorite });
        savedChanged();
      } catch (error) {
        report(error);
      }
    },
    async createFolder(name) {
      try {
        await api.createFolder(name);
        savedChanged();
        return true;
      } catch (error) {
        report(error);
        return false;
      }
    },
    async renameSaved(query, name) {
      try {
        const stored = await api.saveQuery({ ...query, name });
        set((s) => ({ tabs: s.tabs.map((t) => (t.savedId === stored.id ? { ...t, label: stored.name } : t)) }));
        savedChanged();
        return true;
      } catch (error) {
        report(error);
        return false;
      }
    },
    async deleteSaved(id) {
      try {
        await api.deleteSaved(id);
        // Saving such a tab again asks for a name, as for a new query.
        set((s) => ({ tabs: s.tabs.map((t) => (t.savedId === id ? { ...t, savedId: undefined } : t)) }));
        savedChanged();
      } catch (error) {
        report(error);
      }
    },
    async renameFolder(from, to) {
      try {
        await api.renameFolder(from, to);
        savedChanged();
        return true;
      } catch (error) {
        report(error);
        return false;
      }
    },
    async deleteFolder(name) {
      try {
        await api.deleteFolder(name);
        savedChanged();
      } catch (error) {
        report(error);
      }
    },
    closeTab(id) {
      set((s) => {
        if (s.runs[id]?.status === "running" || s.plans[id]?.status === "running") return {};
        const index = s.tabs.findIndex((t) => t.id === id);
        const tabs = s.tabs.filter((t) => t.id !== id);
        // With no tab left there is no selection either.
        if (tabs.length === 0) return { tabs, tabId: 0, selection: "" };
        return { tabs, tabId: s.tabId === id ? tabs[Math.max(0, index - 1)].id : s.tabId };
      });
    },
    pickTab(tabId) {
      useObjects.getState().deselect();
      set({ tabId });
    },
    setSql: (tabId, sql) => set((s) => ({ tabs: s.tabs.map((t) => (t.id === tabId ? { ...t, sql } : t)) })),

    async run(sql, confirmed = false) {
      const { activeId: id, tabId, connected } = get();
      if (!id || !connected[id] || !sql.trim()) return;
      if (busy(get(), id)) {
        get().notify("A query is already running");
        return;
      }
      markUsed(id);
      const savedId = get().tabs.find((t) => t.id === tabId)?.savedId;
      const number = ++seq;
      set((s) => ({ runs: { ...s.runs, [tabId]: { ...startRun(number, id, sql, performance.now()), destructive: confirmed } } }));
      const finish = (change: Partial<Run>) =>
        updateRun(tabId, number, (run) => ({ ...run, ...change, elapsedMs: performance.now() - run.startedAt }));
      try {
        const { queryTimeout } = usePreferences.getState().values;
        const outcome = await api.runQuery(id, sql, confirmed, queryTimeout, (event) =>
          updateRun(tabId, number, (run) => ({ ...applyEvent(run, event), firstMs: run.firstMs ?? performance.now() - run.startedAt })),
        );
        if (outcome.status === "needsConfirmation") finish({ status: "confirm", risks: outcome.risks });
        else {
          finish({ status: "done" });
          if (savedId) await api.markSavedRun(savedId).then(savedChanged, report);
        }
      } catch (error) {
        finish({ status: "failed", error: toDbError(error) });
      }
      get().historyChanged();
    },
    decline() {
      const { tabId, runs } = get();
      if (runs[tabId]) updateRun(tabId, runs[tabId].seq, (run) => ({ ...run, status: "declined" }));
    },
    async cancel() {
      const run = get().runs[get().tabId];
      if (run?.status === "running") await api.cancelQuery(run.connectionId).catch(report);
    },
    setSelection(selection) {
      // Moving the cursor must not render the app again.
      if (selection !== get().selection) set({ selection });
    },
    async explain(sql, confirmed = false) {
      const { activeId: id, tabId, connected } = get();
      if (!id || !connected[id] || !sql.trim()) return;
      if (busy(get(), id)) {
        get().notify("A query is already running");
        return;
      }
      markUsed(id);
      const number = ++seq;
      const started: Explain = { seq: number, connectionId: id, sql, status: "running", startedAt: performance.now() };
      set((s) => ({ plans: { ...s.plans, [tabId]: started } }));
      // A plan whose session was dropped meanwhile is not brought back.
      const finish = (change: Partial<Explain>) =>
        set((s) => (s.plans[tabId]?.seq === number ? { plans: { ...s.plans, [tabId]: { ...started, ...change } } } : {}));
      try {
        const outcome = await api.explainQuery(id, sql, confirmed, usePreferences.getState().values.queryTimeout);
        if (outcome.status === "needsConfirmation") finish({ status: "confirm", risks: outcome.risks });
        else finish({ status: "done", plan: outcome.plan });
      } catch (error) {
        finish({ status: "failed", error: toDbError(error) });
      }
      get().historyChanged();
    },
    declineExplain() {
      set((s) => {
        const plan = s.plans[s.tabId];
        return plan ? { plans: { ...s.plans, [s.tabId]: { ...plan, status: "declined" } } } : {};
      });
    },
    async cancelExplain() {
      const plan = get().plans[get().tabId];
      if (plan?.status === "running") await api.cancelQuery(plan.connectionId).catch(report);
    },
    copyToEditor(sql) {
      get().newTab();
      get().setSql(get().tabId, sql);
      set({ screen: { name: "workspace" } });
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

// The table editor records its Apply; its store cannot import this one.
useTables.subscribe((state, previous) => {
  const applied = Object.entries(previous.tables).some(([key, table]) => table.applying && state.tables[key]?.applying === false);
  if (applied) useApp.getState().historyChanged();
});

useApp.subscribe((state, previous) => {
  if (state.databases !== previous.databases) writeDatabases(state.databases);
});

export const useActive = () => useApp((s) => s.connections.find((c) => c.id === s.activeId) ?? null);

/** The database the editor runs on. */
export const useDatabaseName = () =>
  useApp((s) => (s.activeId && s.databases[s.activeId]) || s.connections.find((c) => c.id === s.activeId)?.database || "");

export function useT() {
  const language = useApp((s) => s.language);
  return (key: string, ...args: (string | number)[]) => translate(language, key, ...args);
}
