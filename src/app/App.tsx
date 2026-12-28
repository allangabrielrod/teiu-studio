import { Suspense, useEffect } from "react";
import { ApprovalDialog } from "../features/approval/ApprovalDialog";
import { ConnectionForm } from "../features/connections/ConnectionForm";
import { DeleteDialog } from "../features/connections/DeleteDialog";
import { DropDialog } from "../features/objects/DropDialog";
import { useTableTitle } from "../features/table/views";
import { Welcome } from "../features/connections/Welcome";
import { FileOpening } from "../features/files/FileOpening";
import { HomeScreen } from "../features/home/HomeScreen";
import { IntegrationScreen } from "../features/integration/IntegrationScreen";
import { useIntegration } from "../features/integration/store";
import { SaveDialog } from "../features/saved/SaveDialog";
import { useDocuments } from "../features/documents/store";
import { CommandSearch } from "../features/search/CommandSearch";
import { Rail, StatusBar, TopBar } from "./Chrome";
import { useIdleDisconnect } from "./idle";
import { useScheduledBackups } from "../features/backup/schedule";
import { isMac } from "./platform";
import { loading, screens, Unsupported } from "./screens";
import { engineOf, worksWith } from "./engines";
import { opensNewTab, opensSearch, opensSettings, savesQuery } from "./shortcuts";
import { useActive, useApp, useT } from "./store";
import { showThemeIcon } from "../theme/appIcon";
import { TitleBar } from "./TitleBar";
import { UpdateDialog } from "../features/update/UpdateDialog";
import { useUpdateSchedule } from "../features/update/schedule";
import { direction } from "../i18n";

export function App() {
  const t = useT();
  const engine = engineOf(useActive());
  const { loaded, load, theme, screen, connections, toast, language, keyConsole } = useApp();
  const fileOpen = useApp((s) => s.tabs.some((tab) => tab.file));

  const settingUp = useIntegration((s) => s.asking);

  useEffect(() => void load(), [load]);
  useEffect(() => void useIntegration.getState().load(), []);
  useIdleDisconnect();
  useScheduledBackups(loaded);
  useUpdateSchedule(loaded);
  useEffect(() => {
    document.documentElement.lang = language;
    document.documentElement.dir = direction(language);
  }, [language]);
  useEffect(() => void showThemeIcon(theme), [theme]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!opensSearch(e)) return;
      // Captured first, so the editor never sees it.
      e.preventDefault();
      e.stopPropagation();
      // Every dialog and waiting overlay has a veil; the search never opens behind one.
      const { loaded, searching, setSearching } = useApp.getState();
      if (loaded && !searching && !document.querySelector(".veil")) setSearching(true);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!opensSettings(e)) return;
      e.preventDefault();
      useApp.getState().show({ name: "settings" });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  useEffect(() => {
    // Replace the webview's context menu, keeping it where text is edited.
    const block = (e: MouseEvent) => {
      if (!(e.target as Element).closest("input, .cm-editor, .grid")) e.preventDefault();
    };
    window.addEventListener("contextmenu", block);
    return () => window.removeEventListener("contextmenu", block);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!opensNewTab(e)) return;
      const { connections, screen, deleting, newTab, show } = useApp.getState();
      if (connections.length === 0 || screen.name === "form" || deleting) return;
      e.preventDefault();
      newTab();
      show({ name: "workspace" });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    const explain = (e: KeyboardEvent) => {
      if (e.key.toLowerCase() !== "e" || e.shiftKey || e.altKey || !(isMac ? e.metaKey : e.ctrlKey)) return;
      const { activeId, screen, deleting, saving, show } = useApp.getState();
      if (!activeId || screen.name === "form" || deleting || saving) return;
      e.preventDefault();
      show({ name: "plan" });
    };
    window.addEventListener("keydown", explain);
    return () => window.removeEventListener("keydown", explain);
  }, []);

  useEffect(() => {
    const save = (e: KeyboardEvent) => {
      if (!savesQuery(e)) return;
      // The webview would otherwise offer to save the page.
      e.preventDefault();
      const { connections, activeId, screen, deleting, askSave, keyConsole } = useApp.getState();
      const { documents, keyValue } = engineOf(connections.find((c) => c.id === activeId));
      // Only the SQL editor, the Redis console and the documents screen have something to save.
      if (connections.length === 0 || screen.name !== "workspace" || deleting || (keyValue && !keyConsole)) return;
      if (!documents) askSave(true);
      else if (useDocuments.getState().selected?.connectionId === activeId) useDocuments.getState().setSaving(true);
    };
    window.addEventListener("keydown", save);
    return () => window.removeEventListener("keydown", save);
  }, []);

  const tableTitle = useTableTitle(screen.name === "table" ? screen.table : null);

  if (!loaded) return <div className={`app t-${theme}`} />;

  // Without connections there is no home to go back to, only the first run. A file
  // opened from the system is still shown.
  const welcome = connections.length === 0 && (screen.name === "home" || (screen.name === "workspace" && !fileOpen));
  const home = !welcome && screen.name === "home";
  // A table is opened from the tree and lives in the SQL workspace.
  const entry = screen.name === "form" || screen.name === "home" ? undefined : screens[screen.name === "table" ? "workspace" : screen.name];
  const workspaceTitle = engine.documents ? "MongoDB documents" : engine.keyValue ? (keyConsole ? "Redis console" : "Redis keys") : null;
  const heading = screen.name === "form" ? (screen.id ? "Edit connection" : "New connection") : screen.name === "table" ? tableTitle : screen.name === "workspace" && workspaceTitle ? workspaceTitle : entry?.title;
  const title = settingUp || welcome || !heading ? "Teiú Studio" : `${t(heading)} — Teiú Studio`;

  return (
    <div className={`app t-${theme}`}>
      <TitleBar title={title} />
      {settingUp ? (
        <IntegrationScreen />
      ) : welcome ? (
        <Welcome />
      ) : home ? (
        <HomeScreen />
      ) : (
        <>
          <TopBar />
          <div className="body">
            <Rail />
            {screen.name === "form" ? (
              <ConnectionForm key={screen.id ?? "new"} id={screen.id} />
            ) : (
              entry && (
                // The table screen keeps the object tree, so the workspace checks it itself.
                screen.name !== "table" && !worksWith(engine, screen.name) ? <Unsupported /> : (
                  <Suspense fallback={loading}>
                    <entry.component />
                  </Suspense>
                )
              )
            )}
          </div>
          <StatusBar />
        </>
      )}
      <DeleteDialog />
      <DropDialog />
      <SaveDialog />
      <CommandSearch />
      <UpdateDialog />
      <ApprovalDialog />
      <FileOpening />
      {toast && <div className="toast" role="status">{toast}</div>}
    </div>
  );
}
