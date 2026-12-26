import { lazy, Suspense, type ComponentType } from "react";
import { ObjectTree } from "../features/tree/ObjectTree";
import { loadMascots } from "../theme";
import { engineOf, worksWith } from "./engines";
import { useActive, useApp, useT, type ToolName } from "./store";

// Each screen is loaded the first time it is shown.
const Workspace = lazy(async () => ({ default: (await import("../features/editor/Workspace")).Workspace }));
// The theme cards show every mascot.
const KeysScreen = lazy(async () => ({ default: (await import("../features/keys/KeysScreen")).KeysScreen }));
const Settings = lazy(async () => {
  const [module] = await Promise.all([import("../features/settings/Settings"), loadMascots()]);
  return { default: module.Settings };
});
const PlanScreen = lazy(async () => ({ default: (await import("../features/plan/PlanScreen")).PlanScreen }));
const ProfilerScreen = lazy(async () => ({ default: (await import("../features/profiler/ProfilerScreen")).ProfilerScreen }));
const HistoryScreen = lazy(async () => ({ default: (await import("../features/history/HistoryScreen")).HistoryScreen }));
const TransferScreen = lazy(async () => ({ default: (await import("../features/transfer/TransferScreen")).TransferScreen }));
const SavedScreen = lazy(async () => ({ default: (await import("../features/saved/SavedScreen")).SavedScreen }));
const BackupScreen = lazy(async () => ({ default: (await import("../features/backup/BackupScreen")).BackupScreen }));
const DiagramScreen = lazy(async () => ({ default: (await import("../features/diagram/DiagramScreen")).DiagramScreen }));
const DocumentsScreen = lazy(async () => ({ default: (await import("../features/documents/DocumentsScreen")).DocumentsScreen }));
const McpScreen = lazy(async () => ({ default: (await import("../features/mcp/McpScreen")).McpScreen }));
const UsersScreen = lazy(async () => ({ default: (await import("../features/users/UsersScreen")).UsersScreen }));
const TableScreen = lazy(async () => ({ default: (await import("../features/table/TableScreen")).TableScreen }));

/** Holds the place of a screen while it loads. */
export const loading = <main className="main" />;

interface ScreenEntry {
  /** Shown in the window title; an English key for `t()`. */
  title: string;
  /** Renders the side panel and the main area, between the rail and the status bar. */
  component: ComponentType;
}

/** Stands where a screen written for PostgreSQL would send it to another engine. */
export function Unsupported() {
  const t = useT();
  const engine = engineOf(useActive());
  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        <div className="state"><span className="mu">{t("This screen does not work with {0} yet.", engine.name)}</span></div>
      </section>
    </main>
  );
}

/** Also shows the table opened from the tree, so the tree keeps what is open. */
function SqlWorkspace() {
  const screen = useApp((s) => s.screen);
  const engine = engineOf(useActive());
  const keyConsole = useApp((s) => s.keyConsole);
  return (
    <>
      <ObjectTree />
      <Suspense fallback={loading}>
        {screen.name !== "table" ? engine.keyValue && !keyConsole ? <KeysScreen /> : engine.documents ? <DocumentsScreen /> : <Workspace /> : worksWith(engine, "table") ? <TableScreen table={screen.table} /> : <Unsupported />}
      </Suspense>
    </>
  );
}

function DiagramWorkspace() {
  return (
    <>
      <ObjectTree />
      <Suspense fallback={loading}>
        <DiagramScreen />
      </Suspense>
    </>
  );
}

function UsersWorkspace() {
  return (
    <>
      <ObjectTree />
      <Suspense fallback={loading}>
        <UsersScreen />
      </Suspense>
    </>
  );
}

/** The screens that exist. A tool in the rail is enabled once it is registered here. */
export const screens: Partial<Record<ToolName, ScreenEntry>> = {
  workspace: { title: "SQL workspace", component: SqlWorkspace },
  settings: { title: "Settings", component: Settings },
  users: { title: "Users and permissions", component: UsersWorkspace },
  plan: { title: "Query planner", component: PlanScreen },
  profiler: { title: "Profiler", component: ProfilerScreen },
  history: { title: "Query history", component: HistoryScreen },
  saved: { title: "Saved queries", component: SavedScreen },
  diagram: { title: "ER diagram", component: DiagramWorkspace },
  transfer: { title: "Import and export", component: TransferScreen },
  backup: { title: "Backup and restore", component: BackupScreen },
  mcp: { title: "AI access (MCP)", component: McpScreen },
};
