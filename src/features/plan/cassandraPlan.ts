/**
 * Turns a Cassandra query trace into the steps shown. A trace is a list of events, each stamped
 * with the time since its node started on the request, so a step takes the time since the event
 * before it on the same node.
 */
import { translate } from "../../i18n";
import type { Plan, Step } from "./plan";

type Translate = (key: string, ...args: (string | number)[]) => string;

interface TraceEvent {
  activity: string | null;
  source: string | null;
  thread: string | null;
  elapsedUs: number | null;
}

export interface CassandraTrace {
  cassandraTrace: {
    durationUs: number | null;
    coordinator: string | null;
    rows: number;
    events: TraceEvent[];
  };
}

export const isCassandraTrace = (json: unknown): json is CassandraTrace =>
  typeof json === "object" && json !== null && "cassandraTrace" in json;

function noteOf(activity: string): string {
  if (/tombstone cells/.test(activity) && !/ 0 tombstone cells/.test(activity)) return "Tombstones mark deleted data, which a read still has to skip.";
  if (/^(Parsing|Preparing statement)/.test(activity)) return "Reads the statement and decides how to run it.";
  if (/(sstable|SSTable|memtable|Read \d+ live rows|index)/.test(activity)) return "Reads the data.";
  return "An event of the trace. Its time is what passed since the one before on the same node.";
}

export function parseCassandraTrace(json: CassandraTrace, t: Translate = (key, ...args) => translate("en-US", key, ...args)): Plan {
  const { events, durationUs, coordinator } = json.cassandraTrace;
  const last: Record<string, number> = {};
  const times = events.map((event) => {
    const node = event.source ?? "";
    const at = event.elapsedUs ?? last[node] ?? 0;
    const taken = Math.max(0, at - (last[node] ?? 0));
    last[node] = at;
    return taken;
  });
  // The server may not have written the total yet.
  const total = durationUs ?? Math.max(0, ...Object.values(last));
  const steps = events.map((event, i): Step => ({
    name: event.activity ?? t("A step of the plan."),
    info: [event.source, event.thread].filter(Boolean).join(" · "),
    depth: event.source === coordinator ? 0 : 1,
    ms: times[i] / 1000,
    share: total > 0 ? Math.min(100, Math.round((times[i] / total) * 100)) : 0,
    note: noteOf(event.activity ?? ""),
  }));
  return { totalMs: total / 1000, steps };
}
