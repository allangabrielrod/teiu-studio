/** What each engine's users screen shows. */
import type { Engine, Role } from "../../ipc";

export type Flag = "login" | "superuser" | "createdb" | "createrole" | "replication" | "connect";

/** `[field, title, help, SQL]`; titles and help are English keys for `t()`. */
export type FlagSpec = readonly [Flag, string, string, string];

export type Scope = "users" | "groups" | "logins";

/** Names of the server's own principals start with this, apart from the database's (SQL Server). */
export const SERVER = "\u0001";

/** A name as the server has it. */
export const label = (name: string) => (name.startsWith(SERVER) ? name.slice(1) : name);

export interface Dialect {
  engine: Engine;
  scopes: Scope[];
  /** A role that cannot log in is a group, so the same one can be either (PostgreSQL). */
  loginIsKind: boolean;
  /** What a group is called. */
  group: "group" | "role";
  /** How the server writes everyone. */
  everyone: string;
  /** Built-in groups that users are usually given. */
  systemGroups: boolean;
  /** An account is `name@host`. */
  hosts: boolean;
  /** New names are uppercase, as the server folds them. */
  uppercase: boolean;
  /** Its statements run in one transaction. */
  atomic: boolean;
  validUntil: boolean;
  /** What a user signs in with is made apart from it: a login (SQL Server). */
  logins: boolean;
  flags(role: Role): FlagSpec[];
  connectionLimit(role: Role): boolean;
  password(role: Role): boolean;
  /** Said where a password is typed; an English key for `t()`. */
  passwordNote: string;
  /** Deleting it hands what it owns to another role. */
  heir(role: Role): boolean;
}

const createUsers = (sql: string): FlagSpec => ["createrole", "Create users", "Can create and change other accounts", sql];

const postgres: Dialect = {
  engine: "postgres",
  scopes: ["users", "groups"],
  loginIsKind: true,
  group: "group",
  everyone: "PUBLIC",
  systemGroups: false,
  hosts: false,
  uppercase: false,
  atomic: true,
  validUntil: true,
  logins: false,
  flags: () => [
    ["login", "Can log in", "Without this, the role works as a group", "LOGIN"],
    ["superuser", "Superuser", "Skips every permission check", "SUPERUSER"],
    ["createdb", "Create databases", "Can create new databases", "CREATEDB"],
    ["createrole", "Create users", "Can create and change other roles", "CREATEROLE"],
    ["replication", "Replication", "Can stream changes to a replica", "REPLICATION"],
  ],
  connectionLimit: () => true,
  password: (role) => role.login,
  passwordNote: "Sent only to the server. Teiú Studio does not save it.",
  heir: () => true,
};

const mysql: Dialect = {
  ...postgres,
  engine: "mysql",
  loginIsKind: false,
  group: "role",
  hosts: true,
  atomic: false,
  validUntil: false,
  flags: (role) => [
    ...(role.group ? [] : [["login", "Can log in", "Turning it off locks the account", "ACCOUNT UNLOCK"] as const]),
    createUsers("CREATE USER"),
  ],
  connectionLimit: (role) => !role.group,
  password: (role) => !role.group,
  passwordNote: "MySQL receives the password in the statement, and rewrites it in its own logs unless --log-raw is on. Without encryption it travels readable.",
  heir: () => false,
};

const sqlserver: Dialect = {
  ...postgres,
  engine: "sqlserver",
  scopes: ["logins", "users", "groups"],
  loginIsKind: false,
  group: "role",
  everyone: "public",
  systemGroups: true,
  validUntil: false,
  logins: true,
  flags: (role) => (role.server && !role.group ? [["login", "Can log in", "Turning it off disables the login", "ENABLE"]] : []),
  connectionLimit: () => false,
  password: (role) => role.server && !role.group,
  passwordNote: "SQL Server receives the password in the statement, and hides it from its traces and audits. Without encryption it travels readable.",
  heir: (role) => !role.server,
};

const oracle: Dialect = {
  ...postgres,
  engine: "oracle",
  loginIsKind: false,
  group: "role",
  systemGroups: true,
  uppercase: true,
  atomic: false,
  validUntil: false,
  flags: (role) => [
    ...(role.group ? [] : [["login", "Account unlocked", "A locked account cannot sign in", "ACCOUNT UNLOCK"] as const]),
    ["connect", "Can log in", "Lets it open a session", "CREATE SESSION"],
    createUsers("CREATE USER"),
  ],
  connectionLimit: () => false,
  password: (role) => !role.group,
  passwordNote: "Oracle receives the password in the statement. Auditing and V$SQL hide it, but SQL traces may record it, and without encryption it travels readable.",
  heir: () => false,
};

export const dialects: Partial<Record<Engine, Dialect>> = { postgres, mysql, sqlserver, oracle };

export const dialectFor = (engine: Engine | undefined): Dialect => dialects[engine ?? "postgres"] ?? postgres;

export const isGroup = (dialect: Dialect, role: Role) => (dialect.loginIsKind ? !role.login : role.group);

export const scopeOf = (dialect: Dialect, role: Role): Scope =>
  isGroup(dialect, role) ? "groups" : role.server ? "logins" : "users";

/** The words of one list, as English keys for `t()`. */
export function words(dialect: Dialect, scope: Scope) {
  const kind = scope === "groups" ? dialect.group : scope === "logins" ? "login" : "user";
  return {
    kind,
    tab: { user: "Users", group: "Groups", role: "Roles", login: "Logins" }[kind],
    create: `New ${kind}`,
    edited: `Modified ${kind}`,
    remove: `Delete ${kind}`,
    removing: `Delete ${kind}…`,
    filter: `Filter ${kind}s`,
  };
}
