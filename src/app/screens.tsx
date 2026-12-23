import type { ComponentType } from "react";
import { Workspace } from "../features/editor/Workspace";
import { Settings } from "../features/settings/Settings";
import { PlanScreen } from "../features/plan/PlanScreen";
import { ProfilerScreen } from "../features/profiler/ProfilerScreen";
import { HistoryScreen } from "../features/history/HistoryScreen";
import { TransferScreen } from "../features/transfer/TransferScreen";
import { ObjectTree } from "../features/tree/ObjectTree";
import { SavedScreen } from "../features/saved/SavedScreen";
import { BackupScreen } from "../features/backup/BackupScreen";
import { DiagramScreen } from "../features/diagram/DiagramScreen";
import { TableScreen } from "../features/table/TableScreen";
import { useApp, type ToolName } from "./store";

interface ScreenEntry {
  /** Shown in the window title; an English key for `t()`. */
  title: string;
  /** Renders the side panel and the main area, between the rail and the status bar. */
  component: ComponentType;
}

/** Also shows the table opened from the tree, so the tree keeps what is open. */
function SqlWorkspace() {
  const screen = useApp((s) => s.screen);
  return (
    <>
      <ObjectTree />
      {screen.name === "table" ? <TableScreen table={screen.table} /> : <Workspace />}
    </>
  );
}

function DiagramWorkspace() {
  return (
    <>
      <ObjectTree />
      <DiagramScreen />
    </>
  );
}

/** The screens that exist. A tool in the rail is enabled once it is registered here. */
export const screens: Partial<Record<ToolName, ScreenEntry>> = {
  workspace: { title: "SQL workspace", component: SqlWorkspace },
  settings: { title: "Settings", component: Settings },
  plan: { title: "Query planner", component: PlanScreen },
  profiler: { title: "Profiler", component: ProfilerScreen },
  history: { title: "Query history", component: HistoryScreen },
  saved: { title: "Saved queries", component: SavedScreen },
  diagram: { title: "ER diagram", component: DiagramWorkspace },
  transfer: { title: "Import and export", component: TransferScreen },
  backup: { title: "Backup and restore", component: BackupScreen },
};
