import type { ComponentType } from "react";
import { useApp, useT } from "../../app/store";
import { DataView } from "./DataView";
import { StructureView } from "./StructureView";
import { tableKey, useTables, type OpenTable, type TableView } from "./store";

export interface ViewProps {
  table: OpenTable;
  /** The view tabs, to start the view's bar with. */
  tabs: React.ReactNode;
}

/** The views of a table. A tab is enabled once it has a component. */
const views: { id: TableView; label: string; title: string; component?: ComponentType<ViewProps> }[] = [
  { id: "data", label: "Data", title: "Table editor", component: DataView },
  { id: "structure", label: "Structure", title: "Table structure", component: StructureView },
  { id: "diagram", label: "Diagram", title: "ER diagram" },
];

const useView = (table: OpenTable | null) => {
  const id = useTables((s) => (table && s.tables[tableKey(table)]?.view) || "data");
  return views.find((view) => view.id === id)!;
};

/** The window title of the view shown for a table. */
export const useTableTitle = (table: OpenTable | null) => useView(table).title;

export function TableScreen({ table }: { table: OpenTable }) {
  const t = useT();
  const current = useView(table);
  const View = current.component!;
  const setView = useTables((s) => s.setView);
  const database = useApp((s) => s.databases[table.connectionId] ?? s.connections.find((c) => c.id === table.connectionId)?.database);
  const connected = useApp((s) => !!s.connected[table.connectionId]);
  const openTable = useApp((s) => s.openTable);

  const tabs = (
    <>
      <b>{table.name}</b>
      {views.map((view) => (
        <button
          key={view.id}
          className={`tab ${view.id === current.id ? "on" : ""}`}
          aria-current={view.id === current.id ? "page" : undefined}
          disabled={!view.component}
          title={view.component ? undefined : t("Not available yet")}
          onClick={() => setView(table, view.id)}
        >
          {t(view.label)}
        </button>
      ))}
    </>
  );

  return (
    <main className="main">
      <section className="panel" style={{ flex: 1 }}>
        {connected && database === table.database ? (
          <View key={tableKey(table)} table={table} tabs={tabs} />
        ) : (
          <>
            <div className="bar">{tabs}</div>
            <div className="state">
              <span className="mu">{connected ? t("This table is in the database {0}.", table.database) : t("Not connected")}</span>
              <button className="btn pri" onClick={() => void openTable(table)}>{t("Connect")}</button>
            </div>
          </>
        )}
      </section>
    </main>
  );
}
