import type { ComponentType } from "react";
import { Workspace } from "../features/editor/Workspace";
import { TransferScreen } from "../features/transfer/TransferScreen";
import { ObjectTree } from "../features/tree/ObjectTree";
import type { ToolName } from "./store";

interface ScreenEntry {
  /** Shown in the window title; an English key for `t()`. */
  title: string;
  /** Renders the side panel and the main area, between the rail and the status bar. */
  component: ComponentType;
}

function SqlWorkspace() {
  return (
    <>
      <ObjectTree />
      <Workspace />
    </>
  );
}

/** The screens that exist. A tool in the rail is enabled once it is registered here. */
export const screens: Partial<Record<ToolName, ScreenEntry>> = {
  workspace: { title: "SQL workspace", component: SqlWorkspace },
  transfer: { title: "Import and export", component: TransferScreen },
};
