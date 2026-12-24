/** The views of a table, apart from their components so the window title does not load them. */
import { tableKey, useTables, type OpenTable, type TableView } from "./store";

export const views: { id: TableView; label: string; title: string }[] = [
  { id: "data", label: "Data", title: "Table editor" },
  { id: "structure", label: "Structure", title: "Table structure" },
  { id: "diagram", label: "Diagram", title: "ER diagram" },
];

export const useView = (table: OpenTable | null) => {
  const id = useTables((s) => (table && s.tables[tableKey(table)]?.view) || "data");
  return views.find((view) => view.id === id)!;
};

/** The window title of the view shown for a table. */
export const useTableTitle = (table: OpenTable | null) => useView(table).title;
