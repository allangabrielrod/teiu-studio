// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile, Review, Role, Roles } from "../../ipc";

const api = vi.hoisted(() => ({
  listRoles: vi.fn(),
  rolePrivileges: vi.fn(),
  previewRoleChanges: vi.fn(),
  previewRoleDrop: vi.fn(),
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

const profile: Profile = { id: "p", name: "shop", engine: "postgres", host: "localhost", port: 5432, database: "shop", user: "admin", ssl: "require", environment: "development", readOnly: false };
const role = (name: string, more: Partial<Role> = {}): Role => ({
  name, login: true, superuser: false, createdb: false, createrole: false, replication: false,
  connectionLimit: -1, validUntil: null, system: false, current: false, inherit: true,
  editable: true, passwordEditable: true, grantable: true, version: "v", group: more.login === false, server: false, connect: false, mapped: null, ...more,
});
const data: Roles = {
  canCreate: true,
  logins: false,
  roles: [role("admin", { current: true, superuser: true }), role("app"), role("readers", { login: false })],
  memberships: [],
};
const review: Review = { token: "t1", statements: ['ALTER ROLE "app" CREATEDB;'], elsewhere: [], owns: 0, atomic: true };

let host: HTMLElement;
let root: Root;

const button = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent!.trim() === label)!;
const click = (label: string) => act(async () => button(label).click());
const checkbox = (title: string) =>
  [...host.querySelectorAll(".uopt")].find((o) => o.textContent!.includes(title))!.querySelector("input")!;
const type = (input: HTMLInputElement, value: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });

async function render(connection: Profile = profile) {
  useApp.setState({ connections: [connection], activeId: "p", connected: { p: true }, databases: {}, writable: {} });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await act(async () => root.render(<UsersScreen />));
}

beforeEach(() => {
  vi.clearAllMocks();
  useUsers.setState({ targets: {} });
  api.listRoles.mockResolvedValue(data);
  api.previewRoleChanges.mockResolvedValue(review);
  api.previewRoleDrop.mockResolvedValue({ token: "d1", statements: ['DROP ROLE "app";'], elsewhere: [], owns: 0, atomic: true });
  api.applyRoleChanges.mockResolvedValue(undefined);
  api.listHistory.mockResolvedValue([]);
  api.completion.mockResolvedValue([]);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("the users screen", () => {
  it("does not let the connection's account be deleted", async () => {
    // Act
    await render();

    // Assert
    expect(button("Delete user…").disabled).toBe(true);
  });

  it("runs nothing before the changes are reviewed", async () => {
    // Arrange
    await render();
    await click("app");

    // Act
    await act(async () => checkbox("Create databases").click());
    await click("Review 1 change");

    // Assert
    expect(api.applyRoleChanges).not.toHaveBeenCalled();
  });

  it("applies the reviewed statements by their token", async () => {
    // Arrange
    await render();
    await click("app");
    await act(async () => checkbox("Create databases").click());
    await click("Review 1 change");

    // Act
    await click("Apply to shop");

    // Assert
    expect(api.applyRoleChanges).toHaveBeenCalledWith("p", "t1", null);
  });

  it("cannot apply on production until writing is enabled", async () => {
    // Arrange
    await render({ ...profile, environment: "production" });
    await click("app");
    await act(async () => checkbox("Create databases").click());

    // Act
    await click("Review 1 change");

    // Assert
    expect(button("Apply to shop").disabled).toBe(true);
  });

  it("cannot apply on a read-only connection", async () => {
    // Arrange
    await render({ ...profile, readOnly: true });
    await click("app");
    await act(async () => checkbox("Create databases").click());

    // Act
    await click("Review 1 change");

    // Assert
    expect(button("Apply to shop").disabled).toBe(true);
  });

  it("keeps the edits when applying fails", async () => {
    // Arrange
    api.applyRoleChanges.mockRejectedValue("denied");
    await render();
    await click("app");
    await act(async () => checkbox("Create databases").click());
    await click("Review 1 change");

    // Act
    await click("Apply to shop");

    // Assert
    expect(checkbox("Create databases").checked).toBe(true);
  });

  it("deletes only after the name is typed", async () => {
    // Arrange
    await render();
    await click("app");
    await click("Delete user…");

    // Act
    await type(host.querySelector<HTMLInputElement>(".udrop input")!, "ap");

    // Assert
    expect(button("Delete user").disabled).toBe(true);
  });

  it("sends the typed name with the deletion", async () => {
    // Arrange
    await render();
    await click("app");
    await click("Delete user…");
    await type(host.querySelector<HTMLInputElement>(".udrop input")!, "app");

    // Act
    await click("Delete user");

    // Assert
    expect(api.applyRoleChanges).toHaveBeenCalledWith("p", "d1", "app");
  });
});
