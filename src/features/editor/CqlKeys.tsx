import { useEffect, useState } from "react";
import { useApp, useT } from "../../app/store";
import { api, type TableKeys } from "../../ipc";

/** The partition and clustering keys of the table the editor's CQL reads. */
export function CqlKeys({ connectionId }: { connectionId: string }) {
  const t = useT();
  const sql = useApp((s) => s.tabs.find((tab) => tab.id === s.tabId)?.sql ?? "");
  const connected = useApp((s) => !!s.connected[connectionId]);
  /** A run may change the schema or, with USE, the keyspace. */
  const ran = useApp((s) => s.historyVersion);
  const [keys, setKeys] = useState<TableKeys | null>(null);

  useEffect(() => {
    if (!connected) return setKeys(null);
    let late = false;
    const timer = setTimeout(() => {
      api.tableKeys(connectionId, sql).then(
        (found) => !late && setKeys(found),
        () => !late && setKeys(null),
      );
    }, 300);
    return () => {
      late = true;
      clearTimeout(timer);
    };
  }, [connectionId, connected, sql, ran]);

  if (!keys) return null;
  const clustering = keys.clustering.map((key) => `${key.name} ${key.descending ? "desc" : "asc"}`).join(", ");
  return (
    <div className="bar wrap under">
      <span className="chip on">{t("Partition key: {0}", keys.partition.join(", "))}</span>
      {clustering && <span className="chip">{t("Clustering: {0}", clustering)}</span>}
    </div>
  );
}
