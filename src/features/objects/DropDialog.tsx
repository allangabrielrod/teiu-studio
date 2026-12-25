import { ConfirmDialog } from "../results/ConfirmDialog";
import { confirmDrop } from "./actions";
import { useObjects } from "./store";

/** The confirmation of a drop asked for in the tree. */
export function DropDialog() {
  const dropping = useObjects((s) => s.dropping);
  if (!dropping) return null;
  return (
    <ConfirmDialog
      title="Drop this object?"
      action="Drop"
      sql={dropping.statement}
      risks={[{ kind: "drop", object: `${dropping.object.schema}.${dropping.object.name}`, rows: null }]}
      onConfirm={() => void confirmDrop()}
      onCancel={() => useObjects.setState({ dropping: null })}
    />
  );
}
