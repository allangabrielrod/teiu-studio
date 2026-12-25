import { useEffect, useState } from "react";
import { api } from "../ipc";
import { useApp, useDatabaseName, useT } from "./store";

export function DatabaseSelect({ connectionId }: { connectionId: string }) {
  const t = useT();
  const current = useDatabaseName();
  const useDatabase = useApp((s) => s.useDatabase);
  const connected = useApp((s) => !!s.connected[connectionId]);
  /** Changes on Refresh and Disconnect, so the list is read again. */
  const version = useApp((s) => s.treeVersion[connectionId] ?? 0);
  /** What picking one connects to, and how it is shown. */
  const [names, setNames] = useState<[string, string][]>([]);

  useEffect(() => {
    if (!connected) return;
    api.treeChildren(connectionId, { kind: "databases" }).then(
      (nodes) => setNames(nodes.map((n) => [n.node.database ?? n.label, n.label])),
      () => setNames([]),
    );
  }, [connectionId, connected, version]);

  return (
    <select aria-label={t("Database")} title={t("Database")} className="database" disabled={!connected} value={current} onChange={(e) => void useDatabase(e.target.value)}>
      {!names.some(([value]) => value === current) && <option value={current}>{current}</option>}
      {names.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
    </select>
  );
}
