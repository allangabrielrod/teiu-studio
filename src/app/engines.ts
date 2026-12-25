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
  /** The mode a new connection starts with, when not Prefer. */
  ssl?: SslMode;
  /** Whether the app has a driver for it; the others are shown disabled. */
  supported: boolean;
  /**
   * Whether what is written for PostgreSQL works with it: the planner, the profiler,
   * backups, the table editor, import, SQL inserts and the formatter.
   */
  allTools: boolean;
  /** The screens not every engine has that work with this one. */
  screens?: string[];
  /** It stores documents: its workspace is the documents screen, not the SQL editor. */
  documents?: boolean;
  /** It stores keys, not tables: the keys screen takes the place of the SQL editor. */
  keyValue?: boolean;
}

const sslModes = (strictest: string): [SslMode, string][] => [["off", "Off"], ["prefer", "Prefer"], ["require", "Require"], ["verify-full", strictest]];
// SQL Server names encryption differently. `prefer` is Mandatory with Trust server certificate.
const encryption: [SslMode, string][] = [["off", "Optional"], ["require", "Mandatory"], ["verify-full", "Strict"]];
const onOff: [SslMode, string][] = [["off", "Off"], ["require", "On"]];

// Oracle's driver always checks the certificate of an encrypted connection.
const verified: [SslMode, string][] = [["off", "Off"], ["verify-full", "On"]];

export const engines: EngineInfo[] = [
  { id: "postgres", name: "PostgreSQL", badge: "PG", port: 5432, database: "postgres", sslModes: sslModes("Verify full"), supported: true, allTools: true },
  { id: "mysql", name: "MySQL", badge: "MY", port: 3306, database: "", sslModes: sslModes("Verify identity"), supported: true, allTools: false, screens: ["table", "structure", "diagram", "format", "import", "profiler", "plan", "backup"] },
  { id: "sqlserver", name: "SQL Server", badge: "MS", port: 1433, database: "master", sslModes: encryption, ssl: "require", supported: true, allTools: false, screens: ["table", "structure", "diagram", "format", "import", "plan", "profiler", "backup"] },
  { id: "oracle", name: "Oracle", badge: "OR", port: 1521, database: "ORCL", sslModes: verified, ssl: "off", supported: true, allTools: false, screens: ["table", "structure", "diagram", "format", "import", "plan", "profiler"] },
  { id: "mongodb", name: "MongoDB", badge: "MG", port: 27017, database: "admin", sslModes: onOff, supported: true, allTools: false, documents: true },
  { id: "redis", name: "Redis", badge: "RD", port: 6379, database: "0", sslModes: onOff, supported: true, allTools: false, screens: ["profiler"], keyValue: true },
  { id: "cassandra", name: "Cassandra", badge: "CS", port: 9042, database: "", sslModes: onOff, ssl: "off", supported: true, allTools: false, screens: ["table", "structure", "diagram", "format", "import", "plan"] },
];

/** A profile without an engine is a PostgreSQL one. */
export const engineOf = (profile: Pick<Profile, "engine"> | null | undefined): EngineInfo =>
  engines.find((e) => e.id === profile?.engine) ?? engines[0];

const limitedScreens = ["plan", "profiler", "diagram", "backup", "table", "structure", "format", "import"];

/** Whether a screen can be used on a connection of this engine. */
export const worksWith = (engine: EngineInfo, screen: string) =>
  // Documents cannot be imported or exported yet; keys can.
  !(engine.documents && screen === "transfer") &&
  (engine.allTools || !limitedScreens.includes(screen) || !!engine.screens?.includes(screen));

/**
 * The contact points and the local datacenter of a Cassandra profile, whose host
 * holds both as `a,b/datacenter1`.
 */
export function cassandraHost(host: string): [contacts: string, datacenter: string] {
  const [contacts, datacenter = ""] = host.split(/\/(.*)/);
  return [contacts, datacenter];
}

export const joinCassandraHost = (contacts: string, datacenter: string) =>
  datacenter ? `${contacts}/${datacenter}` : contacts;

/** A new connection moved to `engine`: what was left at the old engine's defaults follows. */
export function switchEngine(profile: Profile, port: string, engine: EngineInfo): { profile: Profile; port: string } {
  const old = engineOf(profile);
  const database = profile.database === old.database ? engine.database : profile.database;
  // A mode left at the old engine's default follows too.
  const wanted = profile.ssl === (old.ssl ?? "prefer") ? engine.ssl ?? "prefer" : profile.ssl;
  const ssl = engine.sslModes.some(([mode]) => mode === wanted) ? wanted : "off";
  const contacts = old.id === "cassandra" ? cassandraHost(profile.host)[0] : profile.host;
  const host = engine.id === "cassandra" ? joinCassandraHost(contacts, "datacenter1") : contacts;
  return { profile: { ...profile, engine: engine.id, host, database, ssl }, port: port === String(old.port) ? String(engine.port) : port };
}
