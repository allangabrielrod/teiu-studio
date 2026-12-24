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
  const [names, setNames] = useState<string[]>([]);

  useEffect(() => {
    if (!connected) return;
    api.treeChildren(connectionId, { kind: "databases" }).then(
      (nodes) => setNames(nodes.map((n) => n.label)),
      () => setNames([]),
    );
  }, [connectionId, connected, version]);

  return (
    <select aria-label={t("Database")} title={t("Database")} className="database" disabled={!connected} value={current} onChange={(e) => void useDatabase(e.target.value)}>
      {!names.includes(current) && <option value={current}>{current}</option>}
      {names.map((name) => <option key={name} value={name}>{name}</option>)}
    </select>
  );
}
