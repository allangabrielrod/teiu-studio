/** The client tools the app downloads when the computer has none that work. */
import { create } from "zustand";
import { useApp } from "../../app/store";
import { api, toDbError, type DbError, type DownloadedTools, type ToolOffer } from "../../ipc";
import { useBackup } from "./backup";

interface ToolsState {
  installed: DownloadedTools[];
  /** What can be downloaded for a connection. */
  offer: { connectionId: string; tools: ToolOffer } | null;
  /** The download that is running. */
  downloading: { tools: ToolOffer; received: number } | null;
  failure: DbError | null;
  load(): Promise<void>;
  find(connectionId: string): Promise<void>;
  download(connectionId: string, tools: ToolOffer): Promise<void>;
  cancel(): Promise<void>;
  remove(id: string): Promise<void>;
}

export const useTools = create<ToolsState>()((set, get) => {
  const report = (error: unknown) => useApp.getState().notifyError(error);
  return {
    installed: [],
    offer: null,
    downloading: null,
    failure: null,
    async load() {
      try {
        set({ installed: await api.listDownloadedTools() });
      } catch (error) {
        report(error);
      }
    },
    async find(connectionId) {
      set({ offer: null, failure: null });
      try {
        const tools = await api.backupToolOffer(connectionId);
        if (tools) set({ offer: { connectionId, tools } });
      } catch (error) {
        report(error);
      }
    },
    async download(connectionId, tools) {
      if (get().downloading) return;
      set({ downloading: { tools, received: 0 }, failure: null });
      try {
        await api.downloadBackupTools(tools.id, (received) => set({ downloading: { tools, received } }));
        useApp.getState().notify("Backup tools downloaded");
        await useBackup.getState().checkTools(connectionId);
      } catch (error) {
        const found = toDbError(error);
        if (found.kind === "cancelled") report(error);
        else set({ failure: found });
      } finally {
        set({ downloading: null });
        await get().load();
      }
    },
    async cancel() {
      await api.cancelDownload().catch(report);
    },
    async remove(id) {
      try {
        await api.removeDownloadedTools(id);
      } catch (error) {
        report(error);
      }
      await get().load();
      const { activeId } = useApp.getState();
      if (activeId && useApp.getState().connected[activeId]) await useBackup.getState().checkTools(activeId);
    },
  };
});
