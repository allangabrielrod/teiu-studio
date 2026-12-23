import { useEffect } from "react";
import { ConnectionForm } from "../features/connections/ConnectionForm";
import { DeleteDialog } from "../features/connections/DeleteDialog";
import { Welcome } from "../features/connections/Welcome";
import { Rail, StatusBar, TopBar } from "./Chrome";
import { screens } from "./screens";
import { useApp, useT } from "./store";
import { TitleBar } from "./TitleBar";

export function App() {
  const t = useT();
  const { loaded, load, theme, screen, connections, toast, language } = useApp();

  useEffect(() => void load(), [load]);
  useEffect(() => void (document.documentElement.lang = language), [language]);
  useEffect(() => {
    // Replace the webview's context menu, keeping it where text is edited.
    const block = (e: MouseEvent) => {
      if (!(e.target as Element).closest("input, .cm-editor, .grid")) e.preventDefault();
    };
    window.addEventListener("contextmenu", block);
    return () => window.removeEventListener("contextmenu", block);
  }, []);

  if (!loaded) return <div className={`app t-${theme}`} />;

  const welcome = connections.length === 0 && screen.name === "workspace";
  // A table is opened from the tree and lives in the SQL workspace.
  const entry = screen.name === "form" ? undefined : screens[screen.name === "table" ? "workspace" : screen.name];
  const heading = screen.name === "form" ? (screen.id ? "Edit connection" : "New connection") : screen.name === "table" ? "Table editor" : entry?.title;
  const title = welcome || !heading ? "teiu studio" : `${t(heading)} — teiu studio`;

  return (
    <div className={`app t-${theme}`}>
      <TitleBar title={title} />
      {welcome ? (
        <Welcome />
      ) : (
        <>
          <TopBar />
          <div className="body">
            <Rail />
            {screen.name === "form" ? (
              <ConnectionForm key={screen.id ?? "new"} id={screen.id} />
            ) : (
              entry && <entry.component />
            )}
          </div>
          <StatusBar />
        </>
      )}
      <DeleteDialog />
      {toast && <div className="toast" role="status">{toast}</div>}
    </div>
  );
}
