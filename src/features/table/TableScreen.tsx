import type { ComponentType } from "react";
import { missingFeature } from "../../app/server";
import { useApp, useT } from "../../app/store";
import { DiagramView } from "../diagram/DiagramView";
import { DataView } from "./DataView";
import { StructureView } from "./StructureView";
import { tableKey, useTables, type OpenTable, type TableView } from "./store";
import { useView, views } from "./views";

export interface ViewProps {
  table: OpenTable;
  /** The view tabs, to start the view's bar with. */
  tabs: React.ReactNode;
}

const components: Record<TableView, ComponentType<ViewProps>> = { data: DataView, structure: StructureView, diagram: DiagramView };

export function TableScreen({ table }: { table: OpenTable }) {
  const t = useT();
  const current = useView(table);
  const View = components[current.id];
  const setView = useTables((s) => s.setView);
  const database = useApp((s) => s.databases[table.connectionId] ?? s.connections.find((c) => c.id === table.connectionId)?.database);
  const connected = useApp((s) => !!s.connected[table.connectionId]);
  const openTable = useApp((s) => s.openTable);
  const server = useApp((s) => s.servers[table.connectionId]);
  const noStructure = missingFeature(t, server, "structure");

  const tabs = (
    <>
      <b>{table.name}</b>
      {views.map((view) => (
        <button
          key={view.id}
          className={`tab ${view.id === current.id ? "on" : ""}`}
          aria-current={view.id === current.id ? "page" : undefined}
          onClick={() => setView(table, view.id)}
          disabled={view.id === "structure" && !!noStructure}
          title={view.id === "structure" ? noStructure : undefined}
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
