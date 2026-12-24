import type { Engine, Profile, SslMode } from "../ipc";

export interface EngineInfo {
  id: Engine;
  name: string;
  /** Initials of its badge, as in `db-PG`. */
  badge: string;
  port: number;
  /** The database a new connection starts with. */
  database: string;
  sslModes: [SslMode, string][];
  /** Whether the app has a driver for it; the others are shown disabled. */
  supported: boolean;
}

const sslModes = (strictest: string): [SslMode, string][] => [["off", "Off"], ["prefer", "Prefer"], ["require", "Require"], ["verify-full", strictest]];
const onOff: [SslMode, string][] = [["off", "Off"], ["require", "On"]];

export const engines: EngineInfo[] = [
  { id: "postgres", name: "PostgreSQL", badge: "PG", port: 5432, database: "postgres", sslModes: sslModes("Verify full"), supported: true },
  { id: "mysql", name: "MySQL", badge: "MY", port: 3306, database: "", sslModes: sslModes("Verify identity"), supported: false },
  { id: "sqlserver", name: "SQL Server", badge: "MS", port: 1433, database: "", sslModes: sslModes("Verify full"), supported: false },
  { id: "oracle", name: "Oracle", badge: "OR", port: 1521, database: "ORCL", sslModes: onOff, supported: false },
  { id: "mongodb", name: "MongoDB", badge: "MG", port: 27017, database: "admin", sslModes: onOff, supported: false },
  { id: "redis", name: "Redis", badge: "RD", port: 6379, database: "0", sslModes: onOff, supported: false },
  { id: "cassandra", name: "Cassandra", badge: "CS", port: 9042, database: "", sslModes: onOff, supported: false },
];

/** A profile without an engine is a PostgreSQL one. */
export const engineOf = (profile: Pick<Profile, "engine"> | null | undefined): EngineInfo =>
  engines.find((e) => e.id === profile?.engine) ?? engines[0];

/** A new connection moved to `engine`: what was left at the old engine's defaults follows. */
export function switchEngine(profile: Profile, port: string, engine: EngineInfo): { profile: Profile; port: string } {
  const old = engineOf(profile);
  const database = profile.database === old.database ? engine.database : profile.database;
  const ssl = engine.sslModes.some(([mode]) => mode === profile.ssl) ? profile.ssl : "off";
  return { profile: { ...profile, engine: engine.id, database, ssl }, port: port === String(old.port) ? String(engine.port) : port };
}
