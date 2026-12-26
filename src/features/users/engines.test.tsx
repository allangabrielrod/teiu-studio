// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Engine, Profile, Role, Roles, TreeNode } from "../../ipc";

const api = vi.hoisted(() => ({
  listRoles: vi.fn(),
  rolePrivileges: vi.fn(),
  previewRoleChanges: vi.fn(),
  applyRoleChanges: vi.fn(),
  listHistory: vi.fn(),
  completion: vi.fn(),
}));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { UsersScreen } = await import("./UsersScreen");
const { useUsers } = await import("./store");
const { usersView } = await import("./open");

const profile = (engine: Engine): Profile => ({ id: "p", name: "shop", engine, host: "localhost", port: 1, database: "shop", user: "admin", ssl: "require", environment: "development", readOnly: false });
const role = (name: string, more: Partial<Role> = {}): Role => ({
  name, login: true, superuser: false, createdb: false, createrole: false, replication: false,
  connectionLimit: -1, validUntil: null, system: false, current: false, inherit: true,
  editable: true, passwordEditable: true, grantable: true, version: "v", group: false, server: false, connect: false, mapped: null, ...more,
});
const roles = (list: Role[], logins = false): Roles => ({ canCreate: true, logins, memberships: [], roles: list });

let host: HTMLElement;
let root: Root;

const button = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent!.trim() === label)!;
const click = (label: string) => act(async () => button(label).click());
const options = () => [...host.querySelectorAll(".uopt code")].map((c) => c.textContent);

async function render(engine: Engine, data: Roles) {
  api.listRoles.mockResolvedValue(data);
  useApp.setState({ connections: [profile(engine)], activeId: "p", connected: { p: true }, databases: {}, writable: {} });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await act(async () => root.render(<UsersScreen />));
}

async function editAccount(atomic: boolean) {
  api.previewRoleChanges.mockResolvedValue({ token: "t1", statements: ["ALTER USER x ACCOUNT LOCK;"], elsewhere: [], owns: 0, atomic });
  await render("mysql", roles([role("app@%")]));
  await act(async () => host.querySelector<HTMLInputElement>(".uopt input")!.click());
  await click("Review 1 change");
}

beforeEach(() => {
  vi.clearAllMocks();
  useUsers.setState({ targets: {} });
  api.listHistory.mockResolvedValue([]);
  api.completion.mockResolvedValue([]);
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
});

describe("the users screen of other engines", () => {
  it("shows only the attributes a MySQL account has", async () => {
    // Act
    await render("mysql", roles([role("app@%")]));

    // Assert
    expect(options()).toEqual(["ACCOUNT UNLOCK", "CREATE USER"]);
  });

  it("lists SQL Server logins apart from database users", async () => {
    // Arrange
    await render("sqlserver", roles([role("\u0001maria", { server: true }), role("ana")], true));

    // Act
    await click("Logins");

    // Assert
    expect([...host.querySelectorAll(".urow")].map((r) => r.textContent)).toEqual(["maria"]);
  });

  it("warns that the changes of an engine without transactional DDL are not all-or-nothing", async () => {
    // Act
    await editAccount(false);

    // Assert
    expect(host.textContent).toContain("MySQL commits each statement on its own");
  });

  it("does not claim that nothing was applied when a statement fails there", async () => {
    // Arrange
    api.applyRoleChanges.mockRejectedValue("Statement 2 of 2 failed.");
    await editAccount(false);

    // Act
    await click("Apply to shop");

    // Assert
    expect(host.textContent).not.toContain("Nothing was applied");
  });

  it("reads the server again when a statement fails there", async () => {
    // Arrange
    api.applyRoleChanges.mockRejectedValue("Statement 2 of 2 failed.");
    await editAccount(false);
    api.listRoles.mockClear();

    // Act
    await click("Apply to shop");

    // Assert
    expect(api.listRoles).toHaveBeenCalled();
  });
});

describe("the tree", () => {
  const user = (label: string, database: string | null): TreeNode => ({ label, icon: "role", dir: false, expandable: false, node: { kind: "leaf", database } });

  it("opens a MySQL account by its user and host", () => {
    // Act
    const view = usersView("mysql", user("'app'@'%'", null));

    // Assert
    expect(view.selected).toBe("app@%");
  });

  it("opens a SQL Server login apart from the user of the same name", () => {
    // Act
    const view = usersView("sqlserver", user("maria", null));

    // Assert
    expect(view).toEqual({ selected: "\u0001maria", scope: "logins" });
  });
});
