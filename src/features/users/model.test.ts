import { describe, expect, it } from "vitest";
import type { Privileges, Role, Roles } from "../../ipc";
import { diff, emptyDraft, inheritedFrom, nameError, privilegeKey, prune, rebase, toEdits, without, wouldLoop, memberships } from "./model";
import { dialectFor } from "./dialect";

const postgres = dialectFor("postgres");

const role = (name: string, more: Partial<Role> = {}): Role => ({
  name, login: false, superuser: false, createdb: false, createrole: false, replication: false,
  connectionLimit: -1, validUntil: null, system: false, current: false, inherit: true,
  editable: true, passwordEditable: true, grantable: true, group: false, server: false, connect: false, mapped: null, version: "v", ...more,
});

const data: Roles = {
  canCreate: true,
  logins: false,
  roles: [role("app", { login: true }), role("readers"), role("writers"), role("manual")],
  memberships: [
    { group: "readers", member: "writers", inherits: true, admin: false },
    { group: "writers", member: "app", inherits: true, admin: false },
    { group: "manual", member: "app", inherits: false, admin: false },
  ],
};
const privileges: Privileges = {
  version: "s", schema: "public", schemas: ["public"],
  tables: [{ name: "orders", grantable: ["SELECT", "INSERT", "UPDATE", "DELETE"] }],
  implied: [],
  denied: [],
  grants: [
    { role: "readers", table: "orders", privilege: "SELECT" },
    { role: "manual", table: "orders", privilege: "DELETE" },
    { role: null, table: "orders", privilege: "UPDATE" },
  ],
};
const schemas = { public: privileges };
const key = privilegeKey("public", "orders", "SELECT");

describe("inherited privileges", () => {
  it("name the group they come from, through other groups", () => {
    // Act
    const from = inheritedFrom(data, {}, privileges, "app", "orders", "SELECT");

    // Assert
    expect(from).toBe("readers");
  });

  it("leave out a membership that does not inherit", () => {
    // Act
    const from = inheritedFrom(data, {}, privileges, "app", "orders", "DELETE");

    // Assert
    expect(from).toBeNull();
  });

  it("show what everyone has as PUBLIC", () => {
    // Act
    const from = inheritedFrom(data, {}, privileges, "app", "orders", "UPDATE");

    // Assert
    expect(from).toBe("PUBLIC");
  });
});

describe("pending edits", () => {
  it("are dropped when they return to what the server has", () => {
    // Act
    const left = prune(postgres, data, schemas, "app", { groups: { writers: true }, privileges: { [key]: false }, login: true });

    // Assert
    expect(left).toBeNull();
  });

  it("forget the password of a role that no longer logs in", () => {
    // Act
    const left = prune(postgres, data, schemas, "app", { ...emptyDraft, login: false, password: "secret" });

    // Assert
    expect(left?.password).toBeUndefined();
  });

  it("lose the roles that are gone when read again", () => {
    // Act
    const left = rebase(postgres, data, schemas, { ghost: { ...emptyDraft, createdb: true } });

    // Assert
    expect(left).toEqual({});
  });

  it("forget a discarded role, memberships in it included", () => {
    // Act
    const left = without({ team: { ...emptyDraft, create: true }, app: { groups: { team: true }, privileges: {} } }, "team");

    // Assert
    expect(left).toEqual({});
  });

  it("refuse a membership that would form a loop", () => {
    // Act
    const loop = wouldLoop(memberships(data, {}), "readers", "writers");

    // Assert
    expect(loop).toBe(true);
  });

  it("become the edits sent to the server", () => {
    // Act
    const edits = toEdits({ app: { groups: { readers: true, writers: false }, privileges: { [key]: true }, connectionLimit: "" } });

    // Assert
    expect(edits).toEqual([{
      name: "app", create: false, connectionLimit: -1, addGroups: ["readers"], removeGroups: ["writers"],
      privileges: [{ schema: "public", table: "orders", privilege: "SELECT", grant: true }],
    }]);
  });
});

describe("the diff", () => {
  it("never shows the password", () => {
    // Act
    const lines = diff(postgres, data, schemas, { app: { ...emptyDraft, password: "hunter2" } })[0].lines;

    // Assert
    expect(lines).toEqual([{ sign: "−", text: "PASSWORD: ••••••••" }, { sign: "+", text: "PASSWORD: •••••••• (new)" }]);
  });

  it("puts a new group before the changed users", () => {
    // Act
    const names = diff(postgres, data, schemas, { app: { ...emptyDraft, createdb: true }, team: { ...emptyDraft, create: true } }).map((r) => r.name);

    // Assert
    expect(names).toEqual(["team", "app"]);
  });
});

describe("a new name", () => {
  it("has to be lowercase", () => {
    // Act
    const error = nameError(postgres, data, {}, "Maria");

    // Assert
    expect(error).not.toBeNull();
  });

  it("cannot be taken", () => {
    // Act
    const error = nameError(postgres, data, {}, "readers");

    // Assert
    expect(error).toBe("A user or group with this name already exists.");
  });
});
