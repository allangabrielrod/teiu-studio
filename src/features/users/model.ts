/** The users and groups as they would be once the pending edits are applied. */
import type { Membership, Privilege, Privileges, Role, RoleEdit, Roles } from "../../ipc";
import { isGroup, label, type Dialect, type Flag } from "./dialect";

export const PRIVILEGES: Privilege[] = ["SELECT", "INSERT", "UPDATE", "DELETE"];

const FLAGS: Flag[] = ["login", "superuser", "createdb", "createrole", "replication", "connect"];

/** What was changed in one role. A field that is absent is as on the server. */
export interface Draft extends Partial<Record<Flag, boolean>> {
  create?: boolean;
  /** As typed. */
  connectionLimit?: string;
  validUntil?: string;
  password?: string;
  /** Of a new role. */
  group?: boolean;
  server?: boolean;
  loginName?: string;
  /** Whether it belongs to each group that was touched. */
  groups: Record<string, boolean>;
  /** Whether it holds each privilege that was touched, by `privilegeKey`. */
  privileges: Record<string, boolean>;
}

export type Drafts = Record<string, Draft>;
export type Schemas = Record<string, Privileges>;

export const emptyDraft: Draft = { groups: {}, privileges: {} };

export const privilegeKey = (schema: string, table: string, privilege: Privilege) =>
  JSON.stringify([schema, table, privilege]);

const fromKey = (key: string) => JSON.parse(key) as [schema: string, table: string, privilege: Privilege];

const newRole = (name: string): Role => ({
  name, login: false, superuser: false, createdb: false, createrole: false, replication: false,
  connectionLimit: -1, validUntil: null, system: false, current: false, inherit: true,
  editable: true, passwordEditable: true, grantable: true, version: "",
  group: false, server: false, connect: false, mapped: null,
});

const fresh = (name: string, draft: Draft): Role => ({
  ...newRole(name), group: !!draft.group, server: !!draft.server, mapped: draft.loginName ?? null,
});

/** A role with its pending attributes. */
export function role(data: Roles, drafts: Drafts, name: string): Role | undefined {
  const draft = drafts[name];
  const base = data.roles.find((r) => r.name === name) ?? (draft?.create ? fresh(name, draft) : undefined);
  if (!base || !draft) return base;
  const changed = { ...base };
  for (const flag of FLAGS) changed[flag] = draft[flag] ?? base[flag];
  if (draft.connectionLimit !== undefined) changed.connectionLimit = limit(draft.connectionLimit);
  if (draft.validUntil !== undefined) changed.validUntil = draft.validUntil || null;
  return changed;
}

/** Every user and group there would be, by name. */
export function allRoles(data: Roles, drafts: Drafts): Role[] {
  const names = new Set([...data.roles.map((r) => r.name), ...Object.keys(drafts).filter((n) => drafts[n].create)]);
  return [...names].sort().map((name) => role(data, drafts, name)!);
}

const limit = (text: string) => {
  const value = Number.parseInt(text, 10);
  return Number.isNaN(value) ? -1 : Math.max(-1, value);
};

/** The memberships there would be. */
export function memberships(data: Roles, drafts: Drafts): Membership[] {
  const kept = data.memberships.filter((m) => drafts[m.member]?.groups[m.group] !== false);
  const added: Membership[] = [];
  for (const [member, draft] of Object.entries(drafts)) {
    const inherits = data.roles.find((r) => r.name === member)?.inherit ?? true;
    for (const [group, on] of Object.entries(draft.groups)) {
      if (on && !data.memberships.some((m) => m.group === group && m.member === member)) {
        added.push({ group, member, inherits, admin: false });
      }
    }
  }
  return [...kept, ...added];
}

export const groupsOf = (all: Membership[], member: string) =>
  all.filter((m) => m.member === member).map((m) => m.group).sort();

/** The groups `name` belongs to, directly or through others; only the ones that pass `follow`. */
export function ancestors(all: Membership[], name: string, follow: (m: Membership) => boolean = () => true): string[] {
  const seen: string[] = [];
  const walk = (member: string) => {
    for (const m of all) {
      if (m.member !== member || !follow(m) || seen.includes(m.group)) continue;
      seen.push(m.group);
      walk(m.group);
    }
  };
  walk(name);
  return seen;
}

/** Whether making `member` belong to `group` would form a loop. */
export const wouldLoop = (all: Membership[], member: string, group: string) =>
  member === group || ancestors(all, group).includes(member);

/** Predefined roles whose privileges are on no table. */
const predefined: Record<string, Privilege[]> = {
  pg_read_all_data: ["SELECT"],
  pg_write_all_data: ["INSERT", "UPDATE", "DELETE"],
};

/** Whether `name` would hold a privilege itself. */
export function holds(privileges: Privileges, drafts: Drafts, name: string, table: string, privilege: Privilege) {
  return (
    drafts[name]?.privileges[privilegeKey(privileges.schema, table, privilege)] ??
    privileges.grants.some((g) => g.role === name && g.table === table && g.privilege === privilege)
  );
}

/** Whether the server refuses `name` a privilege, whatever grants it. */
export function denied(data: Roles, drafts: Drafts, privileges: Privileges, name: string, table: string, privilege: Privilege) {
  const through = [name, ...ancestors(memberships(data, drafts), name)];
  return privileges.denied.some(
    (d) => (d.role === null || through.includes(d.role)) && d.table === table && d.privilege === privilege,
  );
}

/** Who `name` gets a privilege from, other than a grant of its own on the table: a group,
 * a wider grant or everyone, or else nobody. */
export function inheritedFrom(data: Roles, drafts: Drafts, privileges: Privileges, name: string, table: string, privilege: Privilege, everyone = "PUBLIC"): string | null {
  const groups = ancestors(memberships(data, drafts), name, (m) => m.inherits);
  const wider = (role: string | null) =>
    privileges.implied.find(
      (i) => i.role === role && i.privilege === privilege && (i.table === null || i.table === table),
    );
  const group = groups.find((g) => predefined[g]?.includes(privilege) || holds(privileges, drafts, g, table, privilege) || wider(g));
  if (group) return label(group);
  const own = wider(name);
  if (own) return own.from;
  const all = wider(null) || privileges.grants.some((g) => g.role === null && g.table === table && g.privilege === privilege);
  return all ? everyone : null;
}

/** The draft without what is the same as on the server; `null` if nothing is left. */
export function prune(dialect: Dialect, data: Roles, schemas: Schemas, name: string, draft: Draft): Draft | null {
  const base = data.roles.find((r) => r.name === name) ?? fresh(name, draft);
  const next: Draft = { groups: {}, privileges: {} };
  if (draft.create) {
    next.create = true;
    if (draft.group !== undefined) next.group = draft.group;
    if (draft.server !== undefined) next.server = draft.server;
    if (draft.loginName !== undefined) next.loginName = draft.loginName;
  }
  for (const flag of FLAGS) {
    if (draft[flag] !== undefined && (draft.create || draft[flag] !== base[flag])) next[flag] = draft[flag];
  }
  if (draft.connectionLimit !== undefined && (draft.connectionLimit === "" || limit(draft.connectionLimit) !== base.connectionLimit)) {
    next.connectionLimit = draft.connectionLimit;
  }
  if (draft.validUntil !== undefined && draft.validUntil !== (base.validUntil ?? "")) next.validUntil = draft.validUntil;
  if (draft.password && dialect.password({ ...base, login: draft.login ?? base.login })) next.password = draft.password;
  for (const [group, on] of Object.entries(draft.groups)) {
    if (on !== data.memberships.some((m) => m.group === group && m.member === name)) next.groups[group] = on;
  }
  for (const [key, on] of Object.entries(draft.privileges)) {
    const [schema, table, privilege] = fromKey(key);
    const found = schemas[schema];
    if (!found || on !== holds(found, {}, name, table, privilege)) next.privileges[key] = on;
  }
  const empty = !next.create && Object.keys(next).length === 2 && !Object.keys(next.groups).length && !Object.keys(next.privileges).length;
  return empty ? null : next;
}

/** Forgets what no longer applies after the server's roles were read again. */
export function rebase(dialect: Dialect, data: Roles, schemas: Schemas, drafts: Drafts): Drafts {
  const exists = (name: string) => data.roles.some((r) => r.name === name) || !!drafts[name]?.create;
  const next: Drafts = {};
  for (let [name, draft] of Object.entries(drafts)) {
    if (!exists(name)) continue;
    // Created meanwhile, or by an apply that stopped half way: only what else it lacks is left.
    if (draft.create && data.roles.some((r) => r.name === name)) {
      const { create: _, group: _g, server: _s, loginName: _l, password: _p, ...rest } = draft;
      draft = rest;
    }
    const groups = Object.fromEntries(Object.entries(draft.groups).filter(([group]) => exists(group)));
    const pruned = prune(dialect, data, schemas, name, { ...draft, groups });
    if (pruned) next[name] = pruned;
  }
  return next;
}

/** Drops every trace of a role that is gone. */
export function without(drafts: Drafts, name: string): Drafts {
  return Object.fromEntries(
    Object.entries(drafts)
      .filter(([n]) => n !== name)
      .map(([n, draft]) => {
        const { [name]: _, ...groups } = draft.groups;
        return [n, { ...draft, groups }] as const;
      })
      .filter(([, d]) => d.create || Object.keys(d).length > 2 || Object.keys(d.groups).length || Object.keys(d.privileges).length),
  );
}

export function toEdits(drafts: Drafts): RoleEdit[] {
  return Object.entries(drafts).map(([name, draft]) => {
    const { create, connectionLimit, groups, privileges, ...rest } = draft;
    const groupsThat = (on: boolean) => Object.keys(groups).filter((g) => groups[g] === on).sort();
    return {
      ...rest,
      name,
      create: !!create,
      ...(connectionLimit === undefined ? {} : { connectionLimit: limit(connectionLimit) }),
      addGroups: groupsThat(true),
      removeGroups: groupsThat(false),
      privileges: Object.entries(privileges).map(([key, grant]) => {
        const [schema, table, privilege] = fromKey(key);
        return { schema, table, privilege, grant };
      }),
    };
  });
}

export interface DiffLine {
  sign: "+" | "−";
  text: string;
}

export interface RoleDiff {
  name: string;
  created: boolean;
  group: boolean;
  server: boolean;
  lines: DiffLine[];
}

const MASK = "••••••••";

/** A role as lines of text, the same ones before and after. The password is never in them. */
function describe(dialect: Dialect, found: Role, groups: string[], password: boolean) {
  return [
    ...dialect.flags(found).map(([flag, , , sql]) => `${sql}: ${found[flag]}`),
    ...(dialect.connectionLimit(found) ? [`CONNECTION LIMIT: ${found.connectionLimit}`] : []),
    ...(dialect.validUntil ? [`VALID UNTIL: ${found.validUntil ?? "never"}`] : []),
    ...(dialect.password(found) ? [`PASSWORD: ${password ? `${MASK} (new)` : MASK}`] : []),
    ...(found.mapped ? [`LOGIN: ${label(found.mapped)}`] : []),
    `MEMBER OF: ${groups.map(label).join(", ") || "-"}`,
  ];
}

/** What each edited role loses and gains, new roles and groups first. */
export function diff(dialect: Dialect, data: Roles, schemas: Schemas, drafts: Drafts): RoleDiff[] {
  const after = memberships(data, drafts);
  return Object.entries(drafts)
    .map(([name, draft]) => {
      const now = role(data, drafts, name)!;
      const was = data.roles.find((r) => r.name === name);
      const old = was ? describe(dialect, was, groupsOf(data.memberships, name), false) : [];
      const lines: DiffLine[] = [];
      describe(dialect, now, groupsOf(after, name), !!draft.password).forEach((text, i) => {
        if (old[i] === text) return;
        if (old[i] !== undefined) lines.push({ sign: "−", text: old[i] });
        lines.push({ sign: "+", text });
      });
      const tables = new Map<string, [string, string]>();
      for (const key of Object.keys(draft.privileges)) {
        const [schema, table] = fromKey(key);
        tables.set(`${schema}.${table}`, [schema, table]);
      }
      for (const [title, [schema, table]] of [...tables].sort(([a], [b]) => a.localeCompare(b))) {
        const list = (with_: Drafts) =>
          PRIVILEGES.filter((p) => holds(schemas[schema], with_, name, table, p)).join(", ") || "-";
        if (was) lines.push({ sign: "−", text: `${title}: ${list({})}` });
        lines.push({ sign: "+", text: `${title}: ${list(drafts)}` });
      }
      return { name, created: !was, group: isGroup(dialect, now), server: now.server, lines };
    })
    .sort((a, b) => Number(b.created) - Number(a.created) || Number(b.group) - Number(a.group) || a.name.localeCompare(b.name));
}

/** Why a new name cannot be used, as an English key for `t()`. `key` is how the role
 * would be kept: with its host, or as one of the server. */
export function nameError(dialect: Dialect, data: Roles, drafts: Drafts, name: string, key = name): string | null {
  const shape = dialect.uppercase ? /^[A-Z_][A-Z0-9_]*$/ : /^[a-z_][a-z0-9_]*$/;
  const most = dialect.engine === "postgres" ? 63 : dialect.hosts ? 32 : 128;
  const reserved = ["public", "none"].includes(name.toLowerCase()) || (dialect.engine === "postgres" && name.startsWith("pg_"));
  if (!shape.test(name) || name.length > most || reserved) {
    return dialect.uppercase
      ? "Use uppercase letters, numbers and _, starting with a letter."
      : "Use lowercase letters, numbers and _, starting with a letter.";
  }
  return role(data, drafts, key) ? "A user or group with this name already exists." : null;
}

/** Without characters that are easy to confuse. */
const ALPHABET = "abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";

export function generatePassword(): string {
  // Bytes past the last whole run of the alphabet would favor its start.
  const limit = 256 - (256 % ALPHABET.length);
  let password = "";
  while (password.length < 20) {
    for (const byte of crypto.getRandomValues(new Uint8Array(32))) {
      if (byte < limit && password.length < 20) password += ALPHABET[byte % ALPHABET.length];
    }
  }
  return password;
}
