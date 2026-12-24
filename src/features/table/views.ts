/** The views of a table, apart from their components so the window title does not load them. */
import { engineOf, tableViews } from "../../app/engines";
import { useApp } from "../../app/store";
import { tableKey, useTables, type OpenTable, type TableView } from "./store";

export const views: { id: TableView; label: string; title: string }[] = [
  { id: "data", label: "Data", title: "Table editor" },
  { id: "structure", label: "Structure", title: "Table structure" },
  { id: "diagram", label: "Diagram", title: "ER diagram" },
];

export const useView = (table: OpenTable | null) => {
  const id = useTables((s) => (table && s.tables[tableKey(table)]?.view) || "data");
  const has = useApp((s) => tableViews(engineOf(s.connections.find((c) => c.id === table?.connectionId))).join());
  // A table starts on its data, which not every engine can show.
  const shown = has.split(",").includes(id) ? id : has.split(",")[0];
  return views.find((view) => view.id === shown) ?? views[0];
};

/** The window title of the view shown for a table. */
export const useTableTitle = (table: OpenTable | null) => useView(table).title;
