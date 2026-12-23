import type { Cell, DbError, QueryEvent, Risk } from "../../ipc";

export interface Run {
  /** Tells apart events of this run from those of an older one. */
  seq: number;
  connectionId: string;
  sql: string;
  status: "running" | "done" | "failed" | "confirm" | "declined";
  columns: string[] | null;
  rows: Cell[][];
  affected: number;
  truncated: boolean;
  /** Some value was too long to be kept whole. */
  clipped: boolean;
  startedAt: number;
  elapsedMs: number;
  /** How long until the first result arrived. */
  firstMs: number | null;
  error: DbError | null;
  risks: Risk[];
  /** The user confirmed that the script destroys data. */
  destructive: boolean;
}

export function startRun(seq: number, connectionId: string, sql: string, startedAt: number): Run {
  return {
    seq, connectionId, sql, startedAt,
    status: "running", columns: null, rows: [], affected: 0, truncated: false, clipped: false, elapsedMs: 0, firstMs: null, error: null, risks: [], destructive: false,
  };
}

/** A script may hold several statements: the grid shows the last one that returned columns. */
export function applyEvent(run: Run, event: QueryEvent): Run {
  switch (event.type) {
    case "columns":
      return { ...run, columns: event.names, rows: [], truncated: false, clipped: false };
    case "rows":
      return { ...run, rows: run.rows.concat(event.rows) };
    case "statementEnd":
      return {
        ...run,
        affected: event.affected,
        truncated: run.truncated || event.truncated,
        clipped: run.clipped || event.clipped,
      };
  }
}
