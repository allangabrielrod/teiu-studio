/** The only module that talks to the Rust side. Types mirror src-tauri/src. */
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

/** What a Linux desktop knows about the app. */
export interface IntegrationChoices {
  defaultApp: boolean;
  openWith: boolean;
  menu: boolean;
}

export interface SystemIntegration {
  /** A package already added the menu entry and "Open with". */
  kind: "appImage" | "package";
  /** As the system has them now. */
  choices: IntegrationChoices;
}

export type SslMode = "off" | "prefer" | "require" | "verify-full";
export type Environment = "development" | "staging" | "production";

/** How to sign in to the SSH server. */
export type SshMethod = "key" | "agent" | "password";

export interface Ssh {
  host: string;
  port: number;
  user: string;
  method: SshMethod;
  /** Path of the private key file; empty unless the method is `key`. */
  keyFile: string;
}

export type Engine = "postgres" | "mysql" | "sqlserver" | "oracle" | "mongodb" | "redis" | "cassandra";

export interface Profile {
  id: string;
  name: string;
  /** Absent means PostgreSQL. */
  engine?: Engine;
  host: string;
  port: number;
  database: string;
  user: string;
  ssl: SslMode;
  environment: Environment;
  readOnly: boolean;
  ssh?: Ssh | null;
  /** Only Oracle connections have it; `database` then holds the service name, SID or TNS name. */
  oracle?: OracleOptions | null;
  mongo?: Mongo | null;
  redis?: RedisOptions | null;
}

/** What only a Redis connection has. */
export interface RedisOptions {
  mode: "standalone" | "sentinel" | "cluster";
  /** The name Sentinel knows the master by. */
  master: string;
}

/** What only a MongoDB connection has. */
export interface Mongo {
  /** Empty to connect to the one host alone. */
  replicaSet: string;
  /** The stored secret is a whole connection string, used instead of the other fields. */
  connectionString: boolean;
}

export interface CollectionRef {
  database: string;
  name: string;
}

/** Each part is extended JSON; an empty one is left out. */
export interface FindQuery {
  filter: string;
  sort: string;
  projection: string;
}

export interface CollectionField {
  /** Dot notation, as a filter names it. */
  path: string;
  types: string[];
  /** Sampled documents that have it. */
  count: number;
}

export interface CollectionIndex {
  name: string;
  /** Extended JSON. */
  keys: string;
  unique: boolean;
  /** The other options as extended JSON; empty without any. */
  options: string;
}

export interface CollectionStructure {
  sampled: number;
  fields: CollectionField[];
  indexes: CollectionIndex[];
}

export interface ShownDocument {
  /** MongoDB's extended JSON; cut short, and not parsable, when too long. */
  text: string;
  /** Whether the text gives back exactly the stored document. */
  editable: boolean;
}

export interface DocumentPage {
  documents: ShownDocument[];
  /** Documents that match the filter; `null` when counting took too long. */
  total: number | null;
}

export interface OracleOptions {
  connectBy: "service" | "sid" | "tns";
  role: "default" | "sysdba" | "sysoper";
  /** Folder of a wallet (`ewallet.pem`) and of `tnsnames.ora`. */
  wallet: string;
}

/** A newer version than the one running. */
export interface UpdateInfo {
  version: string;
  currentVersion: string;
  notes: string | null;
  /** In bytes, when the release says it. */
  size: number | null;
}

export interface UpdateProgress {
  received: number;
  total: number | null;
}

/** The editor's tabs, kept across the restart of an update. */
export interface Session {
  tabs: { id: number; label: string; sql: string; savedId?: string; file?: string }[];
  tabId: number;
}

export type ErrorKind = "sql" | "cancelled" | "readOnly" | "connection" | "ssh" | "busy" | "other";

/** An SSH server key the user has not trusted yet. */
export interface HostKey {
  host: string;
  port: number;
  fingerprint: string;
  key: string;
}

export interface DbError {
  kind: ErrorKind;
  /** The app's own messages have `{0}`… where `args` go, to be translated. */
  message: string;
  args?: string[];
  detail: string | null;
  /** As `args`, for a `detail` the app wrote; absent for the server's own. */
  detailArgs?: string[];
  /** A failed import left some of its changes in the database. */
  partial?: boolean;
  hint: string | null;
  line: number | null;
  hostKey?: HostKey | null;
}

export type Cell = string | null;

export type QueryEvent =
  | { type: "columns"; names: string[] }
  | { type: "columnTypes"; types: string[] }
  | { type: "binaryColumns"; columns: number[] }
  | { type: "rows"; rows: Cell[][] }
  | { type: "statementEnd"; affected: number; truncated: boolean; clipped: boolean };

export type ExportFormat = "csv" | "json" | "sql";

export interface ExportOptions {
  format: ExportFormat;
  columnNames: boolean;
  /** CSV only: keeps spreadsheets from reading a value as a formula. */
  guardFormulas: boolean;
}

export type ExportSource =
  | { kind: "results"; name: string; columns: string[]; rows: Cell[][]; binary: number[]; types: string[] }
  | { kind: "table"; schema: string; table: string }
  | { kind: "documents"; collection: CollectionRef; query: FindQuery };

export interface Exported {
  path: string;
  rows: number;
}

/** A file chosen or dropped to be imported. Its path stays on the Rust side. */
export interface PickedFile {
  token: string;
  name: string;
  format: "csv" | "json" | "sql";
}

/** The table that the rows of a CSV or JSON file go into. */
export interface ImportTarget {
  schema: string;
  table: string;
}

export type ImportOutcome =
  | { status: "done"; rows: number; statements: number }
  | { status: "needsConfirmation"; risks: Risk[]; more: number; sql: string; irreversible: boolean };

export interface Risk {
  kind: "delete" | "deleteAll" | "updateAll" | "drop" | "truncate" | "mergeDelete" | "rewrite" | "overwrite" | "replace" | "unknown";
  object: string | null;
  rows: number | null;
}

export type RunOutcome = { status: "done" } | { status: "needsConfirmation"; risks: Risk[] };

export type ExplainOutcome =
  | { status: "done"; plan: unknown }
  | { status: "needsConfirmation"; risks: Risk[] };

/** What one statement has cost since the server's statistics were reset. */
export interface StatementStats {
  id: string;
  calls: number;
  totalMs: number;
  maxMs: number;
  rows: number;
  query: string;
}

export type StatsSnapshot =
  | { status: "notInstalled" }
  | { status: "notLoaded" }
  | { status: "performanceSchemaOff" }
  | { status: "digestsOff" }
  | { status: "noPrivilege" }
  | { status: "profilerOff" }
  | {
      status: "ready";
      statements: StatementStats[];
      /** Statements this role is not allowed to read. */
      hidden: number;
      connections: number;
      maxConnections: number;
    };

export interface NodeRef {
  kind: string;
  database?: string | null;
  schema?: string | null;
  name?: string | null;
}

export interface TreeNode {
  label: string;
  icon: string;
  dir: boolean;
  expandable: boolean;
  node: NodeRef;
}

export type DropOutcome = { status: "done" } | { status: "needsConfirmation"; statement: string };

export interface TableColumns {
  schema: string;
  table: string;
  /** A view or materialized view, not a table. */
  view: boolean;
  columns: { name: string; dataType: string }[];
}

/** The primary key of the table a CQL script reads. */
export interface TableKeys {
  partition: string[];
  clustering: { name: string; descending: boolean }[];
}

export interface HistoryEntry {
  id: string;
  connectionId: string;
  /** The name at the time of the run; the connection may be gone. */
  connectionName: string;
  sql: string;
  /** Milliseconds since the Unix epoch. */
  startedAt: number;
  durationMs: number;
}

export interface SavedQuery {
  /** Empty for a query not saved yet. */
  id: string;
  name: string;
  /** Empty when the query is in no folder. */
  folder: string;
  connectionId: string;
  /** The name when it was saved; the connection may be gone. */
  connectionName: string;
  sql: string;
  favorite: boolean;
  /** Milliseconds since the Unix epoch. */
  lastRunAt: number | null;
}

export interface Library {
  queries: SavedQuery[];
  folders: string[];
}

export interface TableRef {
  database: string;
  schema: string;
  name: string;
}

export interface Column {
  name: string;
  dataType: string;
  nullable: boolean;
  generated: boolean;
}

export interface TableData {
  columns: Column[];
  primaryKey: string[];
  rows: Cell[][];
  /** Row and column of the values that arrived cut. */
  clipped: [number, number][];
}

export interface ColumnValue {
  column: string;
  value: Cell;
}

export type Change =
  | { kind: "insert"; values: ColumnValue[] }
  /** `old` is what was loaded: the change is refused if the row no longer holds it. */
  | { kind: "update"; key: ColumnValue[]; values: ColumnValue[]; old: ColumnValue[] }
  | { kind: "delete"; key: ColumnValue[]; old: ColumnValue[] };

export interface StructureColumn {
  name: string;
  dataType: string;
  nullable: boolean;
  /** The default expression as the server writes it, or `identity`. */
  default: string | null;
  primary: boolean;
  unique: boolean;
  /** The `table.column` each foreign key of this column points at. */
  references: string[];
}

export interface Index {
  name: string;
  columns: string[];
  unique: boolean;
}

export interface TableStructure {
  columns: StructureColumn[];
  indexes: Index[];
}

export interface ColumnDefinition {
  name: string;
  dataType: string;
  nullable: boolean;
  /** A value, not an expression. */
  default: string | null;
}

export interface DiagramColumn {
  name: string;
  dataType: string;
  primary: boolean;
  foreign: boolean;
}

export interface DiagramTable {
  name: string;
  columns: DiagramColumn[];
}

export interface DiagramRelation {
  table: string;
  columns: string[];
  target: string;
  targetColumns: string[];
}

export interface SchemaDiagram {
  tables: DiagramTable[];
  relations: DiagramRelation[];
}

export interface KeyInfo {
  /** Valid UTF-8 as it is, a backslash written twice and other bytes as `\\xNN`. */
  key: string;
  kind: string;
}

export interface KeyPage {
  keys: KeyInfo[];
  /** Where to go on from; `null` when every key was looked at. */
  cursor: string | null;
}

export type KeyValue =
  | { type: "string"; value: string }
  | { type: "hash"; fields: [string, string][] }
  | { type: "list"; items: string[] }
  | { type: "set"; members: string[] }
  /** Members with their scores, the highest first. */
  | { type: "zset"; members: [string, string][] }
  | { type: "other" };

export interface KeyDetails {
  key: string;
  kind: string;
  /** Seconds left; `null` when the key does not expire. */
  ttl: number | null;
  value: KeyValue;
  /** Only the start of the value was read. */
  truncated: boolean;
  /** Some of it is not text, and is shown escaped. */
  binary: boolean;
}

export type SaveKeyOutcome = { status: "done" } | { status: "needsConfirmation"; removed: number };

export interface SlowCommand {
  /** Seconds since the Unix epoch. */
  at: number;
  micros: number;
  command: string;
  client: string;
  /** The node that ran it, in a cluster. */
  node: string | null;
}

export interface SlowLog {
  /** Commands slower than this are logged; `null` when the server does not say. */
  thresholdMicros: number | null;
  /** The slowest first. */
  commands: SlowCommand[];
}

export interface ExportedKeys {
  path: string;
  keys: number;
  /** Keys left out, since their type is not exported. */
  skipped: number;
}

export type KeyImportOutcome =
  | { status: "done"; keys: number }
  /** Keys of the file exist already, and nothing was written. `names` are the first. */
  | { status: "needsConfirmation"; existing: number; names: string[] };

export type BackupContents = "full" | "schema" | "data";

export interface Backup {
  id: string;
  connectionId: string;
  database: string;
  contents: BackupContents;
  /** Milliseconds since the Unix epoch. */
  createdAt: number;
  /** Empty when the backup failed and left no file. */
  path: string;
  size: number | null;
  encrypted: boolean;
  check: "verified" | "notVerified" | "failed";
  /** Made by a schedule, so retention may remove it. */
  scheduled: boolean;
}

export interface ScheduleSettings {
  database: string;
  repeat: "daily" | "weekly";
  /** How many scheduled backups are kept; `null` keeps all. */
  keep: number | null;
  compress: boolean;
}

export interface BackupSchedule extends ScheduleSettings {
  connectionId: string;
  /** When it was turned on, in milliseconds since the Unix epoch. */
  since: number;
  /** When its last backup ended, whether or not it worked. */
  lastRun: number | null;
}

export interface BackupList {
  folder: string;
  /** Newest first. */
  backups: Backup[];
  schedules: BackupSchedule[];
}

/** A table an SQL dump can hold. */
export interface DumpTable {
  schema: string;
  name: string;
  /** The planner's estimate; `null` if the table was never analyzed. */
  rows: number | null;
}

export interface DumpSelection {
  schema: string;
  name: string;
  structure: boolean;
  data: boolean;
}

export interface DumpOptions {
  /** `columns` is `INSERT` with column names. */
  format: "insert" | "columns" | "copy";
  rowsPerInsert: number;
  drop: boolean;
  createDatabase: boolean;
  owners: boolean;
  gzip: boolean;
}

/** Client tools the app can download for a server. */
export interface ToolOffer {
  id: string;
  version: string;
  tools: [string, string];
  /** Bytes to download. */
  size: number;
  origin: string;
}

export interface DownloadedTools {
  id: string;
  /** Bytes on disk. */
  size: number;
}

/** A file chosen to be restored. Its path stays on the Rust side. */
export interface RestoreFile {
  token: string;
  name: string;
  encrypted: boolean;
}

/** `server` is a path on the disk of a SQL Server, which only that server reads. */
export type RestoreSource = { kind: "backup"; id: string } | { kind: "file"; token: string } | { kind: "server"; path: string };

export type RestoreTarget =
  | { kind: "new"; database: string }
  /** `confirmation` is the connection name the user typed, which production needs. */
  | { kind: "replace"; database: string; confirmation: string | null };

export function toDbError(error: unknown): DbError {
  if (typeof error === "object" && error !== null && "kind" in error) return error as DbError;
  return { kind: "other", message: String(error), detail: null, hint: null, line: null };
}

/** A `.sql` file read for an editor tab, or why it was not. */
export type OpenedFile =
  | { status: "opened"; path: string; name: string; text: string }
  | { status: "refused"; error: DbError };

export interface RecentFile {
  path: string;
  name: string;
}

/** A part of the app that needs a newer server than the oldest one it talks to. */
export type ServerFeature = "plan" | "structure" | "backup" | "profiler" | "vectorColumn" | "users" | "readOnlySession";

/** The server a session is on, read when it connected. */
export interface ServerInfo {
  /** Product and version, as `MySQL 8.4.3`. */
  name: string;
  /** The oldest supported one, as `MySQL 8.4`. */
  oldest: string;
  support: "supported" | "older" | "other";
  /** `needs` is null when no version of this product has the feature. */
  missing: { feature: ServerFeature; needs: string | null }[];
}

/** How many places take dropped files to import them. */
let importers = 0;

export interface Role {
  name: string;
  login: boolean;
  superuser: boolean;
  createdb: boolean;
  createrole: boolean;
  replication: boolean;
  /** -1 means no limit. */
  connectionLimit: number;
  /** `YYYY-MM-DD`; `null` when it never expires. */
  validUntil: string | null;
  /** Built into the server. */
  system: boolean;
  /** The account this connection signed in with. */
  current: boolean;
  /** Before PostgreSQL 16, whether it has the privileges of its groups. */
  inherit: boolean;
  editable: boolean;
  passwordEditable: boolean;
  /** Its members can be changed. */
  grantable: boolean;
  version: string;
  /** Holds privileges for others. In PostgreSQL, a role that cannot log in does instead. */
  group: boolean;
  /** Belongs to the whole server (SQL Server logins and server roles). */
  server: boolean;
  /** May open a session (Oracle). */
  connect: boolean;
  /** The login a database user signs in with (SQL Server). */
  mapped: string | null;
}

export interface Membership {
  group: string;
  member: string;
  inherits: boolean;
  admin: boolean;
}

export interface Roles {
  roles: Role[];
  memberships: Membership[];
  canCreate: boolean;
  /** The server has logins apart from the database's users. */
  logins: boolean;
}

export type Privilege = "SELECT" | "INSERT" | "UPDATE" | "DELETE";

export interface Privileges {
  version: string;
  schema: string;
  schemas: string[];
  tables: { name: string; grantable: Privilege[] }[];
  /** Held directly; a `null` role is everyone (`PUBLIC`). */
  grants: { role: string | null; table: string; privilege: Privilege }[];
  /** Held through a wider grant; a `null` table is every one of the schema. */
  implied: { role: string | null; privilege: Privilege; table: string | null; from: string }[];
  /** Refused outright (SQL Server's `DENY`). */
  denied: { role: string | null; table: string; privilege: Privilege }[];
}

export interface PrivilegeEdit {
  schema: string;
  table: string;
  privilege: Privilege;
  grant: boolean;
}

/** What to change in one role; what is left out stays as it is. */
export interface RoleEdit {
  name: string;
  create: boolean;
  login?: boolean;
  superuser?: boolean;
  createdb?: boolean;
  createrole?: boolean;
  replication?: boolean;
  connectionLimit?: number;
  /** Empty removes the expiry. */
  validUntil?: string;
  password?: string;
  addGroups: string[];
  removeGroups: string[];
  privileges: PrivilegeEdit[];
  /** Of a new role: a group, and one of the whole server. */
  group?: boolean;
  server?: boolean;
  connect?: boolean;
  /** Of a new database user: the login it signs in with. */
  loginName?: string;
}

export interface ChangeRequest {
  /** The version of each role as loaded, by name. */
  versions: Record<string, string>;
  schemaVersions: Record<string, string>;
  edits: RoleEdit[];
}

/** What would run, with passwords masked. */
export interface Review {
  /** `null` when it cannot be run yet. */
  token: string | null;
  statements: string[];
  /** Other databases where a role to delete still owns something. */
  elsewhere: string[];
  /** Objects a user to delete owns, which deleting it would take along. */
  owns: number;
  /** The statements run in one transaction: all of them or none. */
  atomic: boolean;
}

export const api = {
  /** Families of the monospaced fonts installed on this computer. */
  installedFonts: () => invoke<string[]>("installed_fonts"),
  /** `null` when this is the newest version. Reads one file from GitHub. */
  checkUpdate: () => invoke<UpdateInfo | null>("check_update"),
  /** `false` when it was cancelled. */
  downloadUpdate(onProgress: (progress: UpdateProgress) => void) {
    const progress = new Channel<UpdateProgress>();
    progress.onmessage = onProgress;
    return invoke<boolean>("download_update", { progress });
  },
  cancelUpdateDownload: () => invoke<void>("cancel_update_download"),
  installUpdateOnQuit: () => invoke<void>("install_update_on_quit"),
  /** Takes back `installUpdateOnQuit`. */
  forgetUpdateOnQuit: () => invoke<void>("forget_update_on_quit"),
  /** Whether ending the app now would roll back or cut short work on a server. */
  uncommittedWork: () => invoke<boolean>("uncommitted_work"),
  /** Returns only if it fails: the app restarts. */
  installUpdateAndRestart: () => invoke<void>("install_update_and_restart"),
  saveSession: (session: Session) => invoke<void>("save_session", { session }),
  /** What was saved, only once. */
  takeSession: () => invoke<Session | null>("take_session"),
  clearSession: () => invoke<void>("clear_session"),
  listRoles: (id: string) => invoke<Roles>("list_roles", { id }),
  rolePrivileges: (id: string, schema: string) => invoke<Privileges>("role_privileges", { id, schema }),
  previewRoleChanges: (id: string, request: ChangeRequest) => invoke<Review>("preview_role_changes", { id, request }),
  previewRoleDrop: (id: string, name: string, heir: string) => invoke<Review>("preview_role_drop", { id, name, heir }),
  /** Runs what was reviewed under `token`; deleting a role also takes its name. */
  applyRoleChanges: (id: string, token: string, typed: string | null) =>
    invoke<void>("apply_role_changes", { id, token, typed }),
  /** `null` where there is nothing to set up: other systems and unpacked builds. */
  systemIntegration: () => invoke<SystemIntegration | null>("system_integration"),
  applySystemIntegration: (choices: IntegrationChoices) =>
    invoke<SystemIntegration>("apply_system_integration", { choices }),
  listConnections: () => invoke<Profile[]>("list_connections"),
  testConnection: (profile: Profile, password: string | null, passphrase: string | null, sshPassword: string | null) =>
    invoke<void>("test_connection", { profile, password, passphrase, sshPassword }),
  /** A `null` password or passphrase keeps the stored one. */
  saveConnection: (profile: Profile, password: string | null, passphrase: string | null, sshPassword: string | null) =>
    invoke<Profile>("save_connection", { profile, password, passphrase, sshPassword }),
  /** Opens a file dialog; `null` if it was dismissed. */
  pickKeyFile: () => invoke<string | null>("pick_key_file"),
  trustHostKey: (hostKey: HostKey) => invoke<void>("trust_host_key", { hostKey }),
  /** `name` is the copy's name. */
  duplicateConnection: (id: string, name: string) => invoke<Profile>("duplicate_connection", { id, name }),
  deleteConnection: (id: string) => invoke<void>("delete_connection", { id }),
  connect: (id: string, database: string | null = null) => invoke<ServerInfo | null>("connect", { id, database }),
  disconnect: (id: string) => invoke<void>("disconnect", { id }),
  /** Closes only if no work would be lost. Resolves with whether it closed. */
  disconnectIfIdle: (id: string) => invoke<boolean>("disconnect_if_idle", { id }),
  treeChildren: (id: string, node: NodeRef) => invoke<TreeNode[]>("tree_children", { id, node }),
  objectDefinition: (id: string, object: NodeRef) => invoke<string>("object_definition", { id, object }),
  /** Drops only when `confirmed` is the statement that would run; otherwise returns it. */
  dropObject: (id: string, object: NodeRef, confirmed: string | null) =>
    invoke<DropOutcome>("drop_object", { id, object, confirmed }),
  /** `record` puts the find in the history. */
  findDocuments: (id: string, collection: CollectionRef, query: FindQuery, skip: number, limit: number, timeout: number | null, record: boolean) =>
    invoke<DocumentPage>("find_documents", { id, collection, query, skip, limit, timeout, record }),
  /** Runs the find under `explain`, which writes nothing. */
  explainDocuments: (id: string, collection: CollectionRef, query: FindQuery, timeout: number | null) =>
    invoke<unknown>("explain_documents", { id, collection, query, timeout }),
  collectionStructure: (id: string, collection: CollectionRef, timeout: number | null) =>
    invoke<CollectionStructure>("collection_structure", { id, collection, timeout }),
  createIndex: (id: string, collection: CollectionRef, keys: string, unique: boolean) =>
    invoke<void>("create_index", { id, collection, keys, unique }),
  dropIndex: (id: string, collection: CollectionRef, name: string, confirmed: boolean) =>
    invoke<void>("drop_index", { id, collection, name, confirmed }),
  documentStatistics: (id: string, database: string) => invoke<StatsSnapshot>("document_statistics", { id, database }),
  profilingLevel: (id: string, database: string) => invoke<number>("profiling_level", { id, database }),
  setProfilingLevel: (id: string, database: string, level: number, confirmed: boolean) =>
    invoke<void>("set_profiling_level", { id, database, level, confirmed }),
  insertDocument: (id: string, collection: CollectionRef, text: string) =>
    invoke<void>("insert_document", { id, collection, text }),
  /** `original` is the text as found: the write is refused if the document changed since. */
  replaceDocument: (id: string, collection: CollectionRef, original: string, text: string) =>
    invoke<void>("replace_document", { id, collection, original, text }),
  deleteDocument: (id: string, collection: CollectionRef, original: string, confirmed: boolean) =>
    invoke<void>("delete_document", { id, collection, original, confirmed }),
  completion: (id: string) => invoke<TableColumns[]>("completion", { id }),
  /** `null` when the script names no table, or the engine has no such keys. */
  tableKeys: (id: string, sql: string) => invoke<TableKeys | null>("table_keys", { id, sql }),
  /** `timeout` is in seconds; `null` leaves the server's own. */
  runQuery(id: string, sql: string, confirmed: boolean, timeout: number | null, onEvent: (e: QueryEvent) => void) {
    const events = new Channel<QueryEvent>();
    events.onmessage = onEvent;
    return invoke<RunOutcome>("run_query", { id, sql, confirmed, timeout, events });
  },
  /** Runs `EXPLAIN ANALYZE`, which executes the statement. */
  explainQuery: (id: string, sql: string, confirmed: boolean, timeout: number | null) =>
    invoke<ExplainOutcome>("explain_query", { id, sql, confirmed, timeout }),
  /** Resolves with `null` when the save dialog is dismissed. `onStart` runs once it has closed. */
  exportData(id: string, source: ExportSource, options: ExportOptions, onStart: () => void) {
    const started = new Channel<boolean>();
    started.onmessage = onStart;
    return invoke<Exported | null>("export_data", { id, source, options, started });
  },
  cancelExport: () => invoke<void>("cancel_export"),
  /** Resolves with `null` when the dialog is dismissed. */
  chooseImportFile: () => invoke<PickedFile | null>("choose_import_file"),
  /** A script with destructive statements runs only once confirmed. */
  importFile: (id: string, token: string, target: ImportTarget | null, confirmed: boolean) =>
    invoke<ImportOutcome>("import_file", { id, token, target, confirmed }),
  cancelImport: () => invoke<void>("cancel_import"),
  /** Reports files dropped on the window. Returns the function that stops it. */
  onFileDrop(onFile: (file: PickedFile) => void, onError: (error: DbError) => void) {
    // While something imports, a drop is its own and opens no tab.
    importers += 1;
    const listeners = Promise.all([
      listen<PickedFile>("import-file", (event) => onFile(event.payload)),
      listen<DbError>("import-file-error", (event) => onError(event.payload)),
    ]);
    return () => {
      importers -= 1;
      void listeners.then((stop) => stop.forEach((unlisten) => unlisten()));
    };
  },
  /** Asks for `.sql` files; none when the dialog is dismissed. */
  chooseSqlFiles: () => invoke<OpenedFile[]>("choose_sql_files"),
  /** Newest first. */
  recentFiles: () => invoke<RecentFile[]>("recent_files"),
  openRecentFile: (path: string) => invoke<OpenedFile>("open_recent_file", { path }),
  /**
   * Reports the `.sql` files the system asks the app to open, those from before
   * the call too, and those dropped on the window where nothing else takes
   * files. Returns the function that stops it.
   */
  onOpenedFiles(onFiles: (files: OpenedFile[]) => void, onError: (error: unknown) => void) {
    const take = (command: string) =>
      void invoke<OpenedFile[]>(command).then((files) => {
        if (files.length > 0) onFiles(files);
      }, onError);
    const listeners = Promise.all([
      listen("files://system", () => take("take_system_files")),
      listen("files://dropped", () => {
        if (importers === 0) take("take_dropped_files");
      }),
    ]);
    void listeners.then(() => take("take_system_files"), onError);
    return () => void listeners.then((stop) => stop.forEach((unlisten) => unlisten()));
  },
  /** Names the `.sql` files dragged over the window that would open in tabs; none once they leave. */
  onFilesDragged(show: (names: string[]) => void) {
    const listener = listen<string[]>("files://dragged", (event) => show(importers === 0 ? event.payload : []));
    return () => void listener.then((unlisten) => unlisten());
  },
  /** Reads the server's statement statistics. */
  profileSnapshot: (id: string) => invoke<StatsSnapshot>("profile_snapshot", { id }),
  cancelQuery: (id: string) => invoke<void>("cancel_query", { id }),
  setWritable: (id: string, writable: boolean) => invoke<void>("set_writable", { id, writable }),
  scanKeys: (id: string, pattern: string, cursor: string | null) => invoke<KeyPage>("scan_keys", { id, pattern, cursor }),
  readKey: (id: string, key: string) => invoke<KeyDetails>("read_key", { id, key }),
  /** `null` removes the expiry. */
  setKeyExpiry: (id: string, key: string, seconds: number | null) => invoke<void>("set_key_expiry", { id, key, seconds }),
  /** Refused when the key no longer holds `old`. */
  saveKey: (id: string, key: string, old: KeyValue, value: KeyValue, confirmed: boolean) =>
    invoke<SaveKeyOutcome>("save_key", { id, key, old, new: value, confirmed }),
  /** Writes a new key; refused if one with that name exists. */
  createKey: (id: string, key: string, value: KeyValue, seconds: number | null) => invoke<void>("create_key", { id, key, value, seconds }),
  deleteKey: (id: string, key: string, confirmed: boolean) => invoke<void>("delete_key", { id, key, confirmed }),
  slowLog: (id: string) => invoke<SlowLog>("slow_log", { id }),
  /** Resolves with `null` when the save dialog is dismissed. `cancelExport` stops it. */
  exportKeys(id: string, pattern: string, onStart: () => void) {
    const started = new Channel<boolean>();
    started.onmessage = onStart;
    return invoke<ExportedKeys | null>("export_keys", { id, pattern, started });
  },
  /** Replaces existing keys only once confirmed. `cancelImport` stops it. */
  importKeys: (id: string, token: string, confirmed: boolean) =>
    invoke<KeyImportOutcome>("import_keys", { id, token, confirmed }),
  /** Newest first. */
  listHistory: () => invoke<HistoryEntry[]>("list_history"),
  clearHistory: () => invoke<void>("clear_history"),
  listSaved: () => invoke<Library>("list_saved"),
  /** Adds the query, or replaces the one with the same id. */
  saveQuery: (query: SavedQuery) => invoke<SavedQuery>("save_query", { query }),
  createFolder: (name: string) => invoke<void>("create_folder", { name }),
  deleteSaved: (id: string) => invoke<void>("delete_saved", { id }),
  /** Refused when a folder named `to` already exists. */
  renameFolder: (from: string, to: string) => invoke<void>("rename_folder", { from, to }),
  /** Its queries are kept, in no folder. */
  deleteFolder: (name: string) => invoke<void>("delete_folder", { name }),
  markSavedRun: (id: string) => invoke<void>("mark_saved_run", { id }),
  tableRows: (id: string, table: TableRef, filter: string) => invoke<TableData>("table_rows", { id, table, filter }),
  previewChanges: (id: string, table: TableRef, changes: Change[]) =>
    invoke<string[]>("preview_changes", { id, table, changes }),
  applyChanges: (id: string, table: TableRef, changes: Change[]) =>
    invoke<void>("apply_changes", { id, table, changes }),
  tableStructure: (id: string, table: TableRef) => invoke<TableStructure>("table_structure", { id, table }),
  schemaDiagram: (id: string, database: string, schema: string) =>
    invoke<SchemaDiagram>("schema_diagram", { id, database, schema }),
  /** Resolves with the path written, or `null` when the save dialog is dismissed. */
  exportDiagram: (name: string, png: Uint8Array) =>
    invoke<string | null>("export_diagram", { name, png: Array.from(png) }),
  previewAddColumn: (id: string, table: TableRef, column: ColumnDefinition) =>
    invoke<string>("preview_add_column", { id, table, column }),
  addColumn: (id: string, table: TableRef, column: ColumnDefinition) =>
    invoke<void>("add_column", { id, table, column }),
  /** Changes the window or dock icon until the app quits. */
  setAppIcon: (png: Uint8Array) => invoke<void>("set_app_icon", { png: Array.from(png) }),
  listBackups: () => invoke<BackupList>("list_backups"),
  /** Resolves with `null` when the dialog is dismissed. */
  chooseBackupFolder: () => invoke<string | null>("choose_backup_folder"),
  /** Fails when the client tools for the server are missing or too old. */
  checkBackupTools: (id: string) => invoke<void>("check_backup_tools", { id }),
  /** `encryption` is the password that encrypts the file. */
  backUp: (id: string, database: string, contents: BackupContents, compress: boolean, encryption: string | null) =>
    invoke<Backup>("back_up", { id, database, contents, compress, encryption }),
  /** Resolves with `null` when the dialog is dismissed. */
  chooseRestoreFile: () => invoke<RestoreFile | null>("choose_restore_file"),
  restoreBackup: (id: string, source: RestoreSource, target: RestoreTarget, encryption: string | null) =>
    invoke<void>("restore_backup", { id, source, target, encryption }),
  cancelBackup: () => invoke<void>("cancel_backup"),
  backupToolOffer: (id: string) => invoke<ToolOffer | null>("backup_tool_offer", { id }),
  listDownloadedTools: () => invoke<DownloadedTools[]>("list_downloaded_tools"),
  /** `onReceived` is told the bytes downloaded so far. */
  downloadBackupTools: (offer: string, onReceived: (bytes: number) => void) => {
    const received = new Channel<number>();
    received.onmessage = onReceived;
    return invoke<void>("download_backup_tools", { package: offer, received });
  },
  cancelDownload: () => invoke<void>("cancel_download"),
  removeDownloadedTools: (offer: string) => invoke<void>("remove_downloaded_tools", { package: offer }),
  listDumpTables: (id: string, database: string) => invoke<DumpTable[]>("list_dump_tables", { id, database }),
  previewSqlDump: (id: string, database: string, tables: DumpSelection[], options: DumpOptions) =>
    invoke<string>("preview_sql_dump", { id, database, tables, options }),
  /** Returns a token for the chosen file, or `null` if the dialog was dismissed. */
  chooseDumpFile: (name: string) => invoke<string | null>("choose_dump_file", { name }),
  exportSqlDump: (id: string, database: string, tables: DumpSelection[], options: DumpOptions, file: string) =>
    invoke<void>("export_sql_dump", { id, database, tables, options, file }),
  /** `null` turns the schedule of the connection off. */
  setBackupSchedule: (id: string, schedule: ScheduleSettings | null) => invoke<void>("set_backup_schedule", { id, schedule }),
  runScheduledBackup: (id: string) => invoke<Backup>("run_scheduled_backup", { id }),
};

// AI access over MCP.

export type McpTool =
  | "describe_schema"
  | "sample_rows"
  | "er_diagram"
  | "run_read"
  | "run_write"
  | "saved_queries"
  | "save_query"
  | "history"
  | "explain"
  | "profile"
  | "export"
  | "import"
  | "list_backups"
  | "backup"
  | "restore";

export type McpAccess = "off" | "ask" | "allow";
export type McpPreset = "none" | "schema" | "read" | "write";

export interface McpLimits {
  /** What happens to DELETE, DROP and TRUNCATE. */
  destructive: "block" | "ask" | "allow";
  /** `null` sets no limit. */
  rows: 100 | 500 | 1000 | null;
  timeoutSeconds: 10 | 30 | 60 | null;
  /** `table.column` or `*.column`. */
  hiddenColumns: string[];
}

/** What one assistant may do on one connection. */
export interface McpGrant {
  allowed: boolean;
  /** The connection's name was typed to let it change production. */
  productionWrites: boolean;
  /** A tool that is absent is off. */
  tools: Partial<Record<McpTool, McpAccess>>;
  limits: McpLimits;
}

export interface McpAssistant {
  id: string;
  name: string;
  createdAt: number;
  /** By connection id. */
  grants: Record<string, McpGrant>;
}

export interface McpToolInfo {
  tool: McpTool;
  /** Never above `ask`, and always off on production. */
  changesData: boolean;
  /** Whether assistants can call it yet. */
  available: boolean;
  engines: Engine[];
}

/** What keeps a read from writing: the database's session, the app, or the session from Oracle 23. */
export type McpReadGuard = "session" | "app" | "depends";

export interface McpOverview {
  enabled: boolean;
  assistants: McpAssistant[];
  tools: McpToolInfo[];
  readGuards: Record<Engine, McpReadGuard>;
}

/** `config` holds the token, which cannot be shown again. */
export interface McpNewToken {
  assistant: McpAssistant;
  config: string;
}

export interface McpActivity {
  at: number;
  assistant: string;
  /** The connection's name; empty when none was named. */
  connection: string;
  tool: string;
  request: string;
  outcome: "done" | "denied" | "refused" | "failed";
  detail: string | null;
  rows: number | null;
}

/** A request waiting for the user. It runs exactly as written in `statement`. */
export interface McpApproval {
  id: string;
  assistant: string;
  connection: string;
  database: string;
  engine: Engine;
  environment: Environment;
  tool: McpTool;
  statement: string;
  /** Rows the statement would change, when that is known. */
  rows: number | null;
  /** Milliseconds since the Unix epoch; after it the answer is no. */
  expiresAt: number;
}

export const mcp = {
  state: () => invoke<McpOverview>("mcp_state"),
  setEnabled: (enabled: boolean) => invoke<void>("set_mcp_enabled", { enabled }),
  createAssistant: (name: string) => invoke<McpNewToken>("create_assistant", { name }),
  /** The token in use stops working. */
  rotateToken: (id: string) => invoke<McpNewToken>("rotate_assistant_token", { id }),
  deleteAssistant: (id: string) => invoke<void>("delete_assistant", { id }),
  /** Takes every database away; the assistant stays in the list. */
  revokeAssistant: (id: string) => invoke<void>("revoke_assistant", { id }),
  /** Resolves with the grant as saved: what a tool may not be is lowered. */
  setGrant: (assistantId: string, connectionId: string, grant: McpGrant) =>
    invoke<McpGrant>("set_grant", { assistantId, connectionId, grant }),
  preset: (connectionId: string, preset: McpPreset) =>
    invoke<Record<McpTool, McpAccess>>("mcp_preset", { connectionId, preset }),
  /** Newest first. */
  activity: () => invoke<McpActivity[]>("mcp_activity"),
  clearActivity: () => invoke<void>("clear_mcp_activity"),
  /** Resolves with `false` when the request no longer waits. */
  answerApproval: (id: string, allow: boolean) => invoke<boolean>("mcp_answer_approval", { id, allow }),
  /**
   * Hands the dialog the requests to show, and says when one is over. Until
   * this is called every request that asks is denied, as it is after the
   * returned function runs.
   */
  async listenForApprovals(show: (approval: McpApproval) => void, close: (id: string) => void) {
    const unlisten = [
      await listen<McpApproval>("mcp://approval", (event) => show(event.payload)),
      await listen<{ id: string }>("mcp://approval-closed", (event) => close(event.payload.id)),
    ];
    const stop = async () => {
      await invoke<void>("mcp_approvals_ready", { ready: false });
      for (const stopListening of unlisten) stopListening();
    };
    try {
      await invoke<void>("mcp_approvals_ready", { ready: true });
      // Those that were waiting before the dialog was, such as across a reload.
      for (const approval of await invoke<McpApproval[]>("mcp_pending_approvals")) show(approval);
    } catch (error) {
      // A dialog that could not start must not be asked.
      await stop();
      throw error;
    }
    return stop;
  },
};

