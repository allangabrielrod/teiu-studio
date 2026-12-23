/** What the home screen shows, taken only from data already on this computer. */
import type { Backup, Profile, SavedQuery, StatsSnapshot } from "../../ipc";
import { slowCount, slowest } from "../profiler/profiler";

export const RECENT_LIMIT = 4;
export const STALE_DAYS = 3;

const DAY = 24 * 60 * 60_000;

/** The last used connections first; those never used keep their order, at the end. */
export function recentConnections(connections: Profile[], lastUsed: Record<string, number>) {
  return [...connections].sort((a, b) => (lastUsed[b.id] ?? 0) - (lastUsed[a.id] ?? 0)).slice(0, RECENT_LIMIT);
}

/** The last run queries first; those never run follow, the newest first. */
export function recentQueries(queries: SavedQuery[]) {
  // Stored oldest first.
  return [...queries].reverse().sort((a, b) => (b.lastRunAt ?? 0) - (a.lastRunAt ?? 0)).slice(0, RECENT_LIMIT);
}

/** The time of day for today, "yesterday" as `t` says it, or the date. */
export function formatLastUsed(usedAt: number, now: number, language: string, t: (key: string) => string) {
  const then = new Date(usedAt);
  const day = new Date(now);
  if (then.toDateString() === day.toDateString()) return then.toLocaleTimeString(language, { hour: "2-digit", minute: "2-digit" });
  day.setDate(day.getDate() - 1);
  if (then.toDateString() === day.toDateString()) return t("yesterday");
  return then.toLocaleDateString(language, { month: "short", day: "numeric" });
}

/** Backups that left a file worth restoring, of connections that still exist, newest first. */
function usable(backups: Backup[], connections: Profile[]) {
  return backups
    .filter((b) => b.path && b.check !== "failed" && connections.some((c) => c.id === b.connectionId))
    .sort((a, b) => b.createdAt - a.createdAt);
}

/**
 * The newest backup of each database whose newest is older than `STALE_DAYS`.
 * A database never backed up here is left out: it may be backed up elsewhere.
 */
export function staleBackups(backups: Backup[], connections: Profile[], now: number) {
  const newest = new Map<string, Backup>();
  for (const backup of usable(backups, connections)) {
    const key = JSON.stringify([backup.connectionId, backup.database]);
    if (!newest.has(key)) newest.set(key, backup);
  }
  return [...newest.values()].filter((b) => now - b.createdAt > STALE_DAYS * DAY);
}

export const lastVerified = (backups: Backup[], connections: Profile[]) =>
  usable(backups, connections).find((b) => b.check === "verified");

/**
 * The slow statements the profiler last read in this run of the app. `target` is the
 * profiler's `id/host:port/database`; a connection that moved since is left out.
 */
export function slowQueries(target: string, snapshot: StatsSnapshot | null, connections: Profile[]) {
  if (snapshot?.status !== "ready") return null;
  const count = slowCount(snapshot.statements);
  const prefix = (c: Profile) => `${c.id}/${c.host}:${c.port}/`;
  const connection = connections.find((c) => target.startsWith(prefix(c)));
  if (!connection || count === 0) return null;
  return {
    connectionId: connection.id,
    database: target.slice(prefix(connection).length),
    count,
    slowest: slowest(snapshot.statements)[0],
  };
}
