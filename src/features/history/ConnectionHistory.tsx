import { filterHistory, useHistory } from "./history";
import { HistoryTable, NoHistory } from "./HistoryTable";

/** The History view tab: what was run on one connection. */
export function ConnectionHistory({ connectionId }: { connectionId: string }) {
  const entries = useHistory();
  if (!entries) return <div className="state" />;
  const own = filterHistory(entries, "", connectionId);
  return own.length ? <HistoryTable entries={own} /> : <NoHistory />;
}
