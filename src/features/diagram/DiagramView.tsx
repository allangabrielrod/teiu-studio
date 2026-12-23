import type { ViewProps } from "../table/TableScreen";
import { Diagram } from "./Diagram";

/** The diagram as a view of a table: its schema, with the table pointed out. */
export function DiagramView({ table, tabs }: ViewProps) {
  return (
    <Diagram
      connectionId={table.connectionId}
      database={table.database}
      schema={table.schema}
      current={table.name}
      lead={tabs}
    />
  );
}
