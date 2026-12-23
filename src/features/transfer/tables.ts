import { useApp } from "../../app/store";
import type { TableColumns } from "../../ipc";

// One array for every "no tables": a new one on each read would render forever.
const NONE: TableColumns[] = [];

/** The tables of the database the current connection is on. */
export const useTableList = () =>
  useApp((s) => (s.activeId && s.connected[s.activeId] && s.completion[s.activeId]) || NONE);
