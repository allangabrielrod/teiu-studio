import type { ComponentType } from "react";
import { Workspace } from "../features/editor/Workspace";
import { ObjectTree } from "../features/tree/ObjectTree";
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

/** The screens that exist. A tool in the rail is enabled once it is registered here. */
export const screens: Partial<Record<ToolName, ScreenEntry>> = {
  workspace: { title: "SQL workspace", component: SqlWorkspace },
};
