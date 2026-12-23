// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backup, Profile } from "../../ipc";

const backUp = vi.fn();
const restoreBackup = vi.fn();
const listBackups = vi.fn();
const checkBackupTools = vi.fn();
vi.mock("../../ipc", () => ({
  api: {
    backUp,
    restoreBackup,
    listBackups,
    checkBackupTools,
    treeChildren: vi.fn(async () => [{ label: "shop" }]),
    completion: vi.fn(async () => []),
    setWritable: vi.fn(),
    cancelBackup: vi.fn(),
  },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useBackup } = await import("./backup");
const { BackupScreen } = await import("./BackupScreen");

const connection: Profile = {
  id: "c", name: "live", host: "localhost", port: 5432, database: "shop", user: "u",
  ssl: "off", environment: "development", readOnly: false,
};
const production: Profile = { ...connection, environment: "production" };
const backup: Backup = {
  id: "b", connectionId: "c", database: "shop", contents: "full", createdAt: 0,
  path: "/b/shop.dump", size: 10, encrypted: false, check: "verified",
};

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<BackupScreen />));
const button = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!;
const click = (name: string) => act(async () => button(name).click());
const type = (input: HTMLInputElement | HTMLSelectElement, value: string) =>
  act(async () => {
    const proto = Object.getPrototypeOf(input);
    Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event(input instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
  });
const connectTo = (profile: Profile) =>
  useApp.setState({ connections: [profile], activeId: "c", connected: { c: true }, writable: {}, databases: {}, completion: {} });
const chooseReplace = async () => {
  await click("Restore…");
  const into = [...host.querySelectorAll("select")].find((s) => s.querySelector('option[value="replace"]'))!;
  await type(into, "replace");
};

describe("BackupScreen", () => {
  beforeEach(() => {
    backUp.mockReset().mockResolvedValue(backup);
    restoreBackup.mockReset().mockResolvedValue(undefined);
    listBackups.mockReset().mockResolvedValue({ folder: "/b", backups: [backup] });
    checkBackupTools.mockReset().mockResolvedValue(undefined);
    useBackup.setState({ backups: [], problem: null, running: null, picked: null, failure: null, restored: null });
    connectTo(connection);
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("says when the client tools are missing", async () => {
    // Arrange
    checkBackupTools.mockRejectedValue({ kind: "other", message: "pg_dump was not found on this computer", detail: null, hint: null, line: null });

    // Act
    await render();

    // Assert
    expect(host.querySelector('[role="alert"]')!.textContent).toBe("pg_dump was not found on this computer");
  });

  it("backs up the current database", async () => {
    // Arrange
    await render();

    // Act
    await click("Back up shop");

    // Assert
    expect(backUp).toHaveBeenCalledWith("c", "shop", "full", true, null);
  });

  it("does not encrypt until the password is repeated", async () => {
    // Arrange
    await render();
    const encrypt = [...host.querySelectorAll("label")].find((l) => l.textContent === "Encrypt with a password")!;
    await act(async () => encrypt.querySelector("input")!.click());

    // Act
    await type(host.querySelector<HTMLInputElement>('input[type="password"]')!, "secret");

    // Assert
    expect(button("Back up shop").disabled).toBe(true);
  });

  it("shows the schedule as not available", async () => {
    // Act
    await render();

    // Assert
    const schedule = host.querySelector('[aria-label="Schedule"]')!;
    expect([...schedule.querySelectorAll("select")].every((s) => s.disabled)).toBe(true);
  });

  it("restores into a new database by default", async () => {
    // Arrange
    await render();
    await click("Restore…");

    // Act
    await click("Start restore");

    // Assert
    expect(restoreBackup).toHaveBeenCalledWith("c", { kind: "backup", id: "b" }, { kind: "new", database: "shop_restored" }, null);
  });

  it("asks before replacing a database", async () => {
    // Arrange
    await render();
    await chooseReplace();

    // Act
    await click("Start restore");

    // Assert
    expect(restoreBackup).not.toHaveBeenCalled();
  });

  it("needs the connection name to replace on production", async () => {
    // Arrange
    connectTo(production);
    useApp.setState({ writable: { c: true } });
    await render();
    await chooseReplace();

    // Act
    await click("Start restore");

    // Assert
    expect(button("Replace database").disabled).toBe(true);
  });

  it("sends the typed name with a replacement on production", async () => {
    // Arrange
    connectTo(production);
    useApp.setState({ writable: { c: true } });
    await render();
    await chooseReplace();
    await click("Start restore");
    await type(host.querySelector<HTMLInputElement>('[role="alertdialog"] input')!, "live");

    // Act
    await click("Replace database");

    // Assert
    expect(restoreBackup).toHaveBeenCalledWith("c", { kind: "backup", id: "b" }, { kind: "replace", database: "shop", confirmation: "live" }, null);
  });

  it("cannot restore on production until writing is enabled", async () => {
    // Arrange
    connectTo(production);
    await render();

    // Act
    await click("Restore…");

    // Assert
    expect(button("Start restore").disabled).toBe(true);
  });

  it("offers no way to write on a read-only connection", async () => {
    // Arrange
    connectTo({ ...production, readOnly: true });
    await render();

    // Act
    await click("Restore…");

    // Assert
    expect(button("Enable writing")).toBeUndefined();
  });

  it("does not offer a new database for a backup with data only", async () => {
    // Arrange
    listBackups.mockResolvedValue({ folder: "/b", backups: [{ ...backup, contents: "data" }] });
    await render();

    // Act
    await click("Restore…");

    // Assert
    expect(host.querySelector<HTMLOptionElement>('option[value="new"]')!.disabled).toBe(true);
  });
});
