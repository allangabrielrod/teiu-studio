/** Turns cumulative statement statistics snapshots into figures over time. */
import type { Engine, StatementStats } from "../../ipc";
import { parseFind } from "../documents/find";

export const SLOW_MS = 40;
export const CHART_MINUTES = 24;
export const TOP = 20;

const MINUTE = 60_000;

/** What finished between two snapshots, taken `spanMs` apart. */
export interface Sample {
  at: number;
  spanMs: number;
  calls: number;
  totalMs: number;
}

/** What each statement did since `before`. */
export function since(before: StatementStats[], after: StatementStats[]): StatementStats[] {
  const old = new Map(before.map((s) => [s.id, s]));
  return after.flatMap((s) => {
    const previous = old.get(s.id);
    // Fewer calls than before: the statistics were reset, so all of it is new.
    const base = previous && previous.calls <= s.calls ? previous : undefined;
    const calls = s.calls - (base?.calls ?? 0);
    return calls > 0
      ? [{ ...s, calls, totalMs: s.totalMs - (base?.totalMs ?? 0), rows: s.rows - (base?.rows ?? 0) }]
      : [];
  });
}

export function sample(before: StatementStats[], after: StatementStats[], at: number, spanMs: number): Sample {
  const done = since(before, after);
  return { at, spanMs, calls: done.reduce((n, s) => n + s.calls, 0), totalMs: done.reduce((n, s) => n + s.totalMs, 0) };
}

/** Calls per minute and mean latency over the last minute; `null` before there is a sample. */
export function lastMinute(samples: Sample[], now: number) {
  const recent = samples.filter((s) => now - s.at < MINUTE);
  const spanMs = recent.reduce((n, s) => n + s.spanMs, 0);
  if (!spanMs) return null;
  const calls = recent.reduce((n, s) => n + s.calls, 0);
  return {
    perMinute: Math.round((calls * MINUTE) / spanMs),
    meanMs: calls ? recent.reduce((n, s) => n + s.totalMs, 0) / calls : null,
  };
}

/** Mean latency of each of the last minutes, oldest first; `null` where nothing finished. */
export function minuteMeans(samples: Sample[], now: number): (number | null)[] {
  const calls = new Array<number>(CHART_MINUTES).fill(0);
  const total = new Array<number>(CHART_MINUTES).fill(0);
  for (const s of samples) {
    const ago = Math.floor((now - s.at) / MINUTE);
    if (ago < 0 || ago >= CHART_MINUTES) continue;
    calls[CHART_MINUTES - 1 - ago] += s.calls;
    total[CHART_MINUTES - 1 - ago] += s.totalMs;
  }
  return calls.map((n, i) => (n ? total[i] / n : null));
}

/** Which of those minutes were slow, as how many minutes ago, oldest first. */
export const slowMinutes = (means: (number | null)[]) =>
  means.flatMap((ms, i) => (ms !== null && ms > SLOW_MS ? [means.length - 1 - i] : []));

export const meanMs = (s: StatementStats) => s.totalMs / s.calls;

export const slowest = (statements: StatementStats[]) =>
  statements.filter((s) => s.calls > 0).sort((a, b) => meanMs(b) - meanMs(a)).slice(0, TOP);

export const slowCount = (statements: StatementStats[]) =>
  statements.filter((s) => s.calls > 0 && meanMs(s) > SLOW_MS).length;

export const formatMs = (ms: number) => `${ms.toFixed(ms >= 10 ? 0 : ms >= 1 ? 1 : 2)} ms`;

/** How the planner can take a statement: as it is, after values are filled in, or not at all. */
/** The declarations SQL Server puts before a parameterized statement: `(@1 int,@2 decimal(10,2))`. */
const declarations = /^\((?=@)(?:[^()]|\([^()]*\))*\)/;

export function explainable(query: string, engine: Engine = "postgres"): "ready" | "needsValues" | null {
  if (engine === "mongodb") return wholeFind(query) ? "ready" : null;
  const sent = engine === "sqlserver" ? query.replace(declarations, "") : query;
  const text = sent.replace(/^(\s|\/\*[\s\S]*?\*\/|--[^\n]*\n)+/, "");
  const mysql = engine === "mysql";
  // A cut statement is no longer the statement. MySQL marks its own cut with "...".
  if (!/^(select|with|insert|update|delete|merge)\b/i.test(text) || text.endsWith("…") || (mysql && text.endsWith("..."))) return null;
  // SQL Server names them, and variables too, `@name`.
  if (engine === "sqlserver") return /(^|[^@\w])@\w/.test(text) ? "needsValues" : "ready";
  // Bind variables, `:name` or `:1`, outside strings.
  if (engine === "oracle") return /:["\w]/.test(text.replace(/'[^']*'/g, "''")) ? "needsValues" : "ready";
  // The statistics replace constants with $1, $2… (MySQL: ? and ...), which have no value to run with.
  return (mysql ? /\?|\(\.\.\.\)/ : /\$\d/).test(text) ? "needsValues" : "ready";
}

/** A find whose parts are all there to be read: one cut short is not. */
function wholeFind(text: string) {
  const find = parseFind(text);
  if (!find) return false;
  try {
    Object.values(find.query).forEach((part) => part && JSON.parse(part));
    return true;
  } catch {
    return false;
  }
}

/** A MySQL digest writes `COUNT ( * )`, which the server refuses with that space. */
export const runnable = (query: string, engine: Engine) =>
  engine === "mysql" ? query.replace(/\b([A-Z_0-9]+) \(/g, "$1(") : engine === "sqlserver" ? query.replace(declarations, "") : query;
