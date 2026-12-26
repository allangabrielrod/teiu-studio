// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backup, BackupSchedule, Profile } from "../../ipc";

const backUp = vi.fn();
const restoreBackup = vi.fn();
const listBackups = vi.fn();
const checkBackupTools = vi.fn();
const setBackupSchedule = vi.fn();
vi.mock("../../ipc", () => ({
  api: {
    backUp,
    restoreBackup,
    listBackups,
    checkBackupTools,
    setBackupSchedule,
    treeChildren: vi.fn(async () => [{ label: "shop" }]),
    completion: vi.fn(async () => []),
    setWritable: vi.fn(),
    cancelBackup: vi.fn(),
    backupToolOffer: vi.fn(async () => null),
    listDownloadedTools: vi.fn(async () => []),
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
  path: "/b/shop.dump", size: 10, encrypted: false, check: "verified", scheduled: false,
};
const schedule: BackupSchedule = { connectionId: "c", database: "shop", repeat: "daily", keep: 7, compress: true, since: 0, lastRun: null };
const listing = { folder: "/b", backups: [backup], schedules: [] as BackupSchedule[] };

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
const scheduleSelect = (option: string) =>
  host.querySelector<HTMLOptionElement>(`[aria-label="Schedule"] option[value="${option}"]`)!.closest("select")!;
const repeat = () => scheduleSelect("weekly");
const keep = () => scheduleSelect("30");
const chooseReplace = async () => {
  await click("Restore…");
  const into = [...host.querySelectorAll("select")].find((s) => s.querySelector('option[value="replace"]'))!;
  await type(into, "replace");
};

describe("BackupScreen", () => {
  beforeEach(() => {
    backUp.mockReset().mockResolvedValue(backup);
    restoreBackup.mockReset().mockResolvedValue(undefined);
    listBackups.mockReset().mockResolvedValue(listing);
    setBackupSchedule.mockReset().mockResolvedValue(undefined);
    checkBackupTools.mockReset().mockResolvedValue(undefined);
    useBackup.setState({ backups: [], schedules: [], problem: null, running: null, picked: null, failure: null, restored: null, tab: "full" });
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

  it("shows the schedule off until the user turns it on", async () => {
    // Act
    await render();

    // Assert
    expect(repeat().value).toBe("off");
  });

  it("offers a schedule to a tunneled connection", async () => {
    // Arrange
    connectTo({ ...connection, ssh: { host: "jump", port: 22, user: "u", method: "key", keyFile: "/k" } });

    // Act
    await render();

    // Assert
    expect(repeat().disabled).toBe(false);
  });

  it("turns the schedule on for the current database", async () => {
    // Arrange
    await render();

    // Act
    await type(repeat(), "daily");

    // Assert
    expect(setBackupSchedule).toHaveBeenCalledWith("c", { database: "shop", repeat: "daily", keep: 7, compress: true });
  });

  it("saves nothing while the schedule is off", async () => {
    // Arrange
    await render();

    // Act
    await type(keep(), "all");

    // Assert
    expect(setBackupSchedule).not.toHaveBeenCalled();
  });

  it("saves what to keep on a schedule that is on", async () => {
    // Arrange
    listBackups.mockResolvedValue({ ...listing, schedules: [schedule] });
    await render();

    // Act
    await type(keep(), "all");

    // Assert
    expect(setBackupSchedule).toHaveBeenCalledWith("c", { database: "shop", repeat: "daily", keep: null, compress: true });
  });

  it("turns the schedule off", async () => {
    // Arrange
    listBackups.mockResolvedValue({ ...listing, schedules: [schedule] });
    await render();

    // Act
    await type(repeat(), "off");

    // Assert
    expect(setBackupSchedule).toHaveBeenCalledWith("c", null);
  });

  it("says that scheduled backups need the app and the computer on", async () => {
    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("Scheduled backups run only while Teiú Studio and your computer are on.");
  });

  it("marks the backups made by the schedule", async () => {
    // Arrange
    listBackups.mockResolvedValue({ ...listing, backups: [{ ...backup, scheduled: true }] });

    // Act
    await render();

    // Assert
    expect(host.querySelector("tbody")!.textContent).toContain("Full · Scheduled");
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

  it("says beside the button that a read-only connection cannot restore", async () => {
    // Arrange
    connectTo({ ...production, readOnly: true });
    await render();

    // Act
    await click("Restore…");

    // Assert
    expect(host.querySelector(".restore-blocked")?.textContent).toBe("This connection is read-only. Edit the connection to restore.");
  });

  it("does not offer a new database for a backup with data only", async () => {
    // Arrange
    listBackups.mockResolvedValue({ ...listing, backups: [{ ...backup, contents: "data" }] });
    await render();

    // Act
    await click("Restore…");

    // Assert
    expect(host.querySelector<HTMLOptionElement>('option[value="new"]')!.disabled).toBe(true);
  });

  it("gives each of its panels a key of its own", async () => {
    // Arrange
    const errors = vi.spyOn(console, "error").mockImplementation(() => {});
    connectTo(connection);

    // Act
    await render();

    // Assert
    const messages = errors.mock.calls.map((call) => String(call[0]));
    errors.mockRestore();
    expect(messages.filter((message) => message.includes("same key"))).toEqual([]);
  });

  it("gives the backup folder the whole width of the form", async () => {
    // Arrange
    connectTo(connection);

    // Act
    await render();

    // Assert
    expect(host.querySelector<HTMLInputElement>('input[aria-label="Save to"]')!.closest<HTMLElement>(".field")!.style.gridColumn).toBe("1 / -1");
  });
});

describe("BackupScreen of a MySQL connection", () => {
  const mysql: Profile = { ...connection, engine: "mysql" };

  beforeEach(() => {
    restoreBackup.mockReset().mockResolvedValue(undefined);
    listBackups.mockReset().mockResolvedValue(listing);
    checkBackupTools.mockReset().mockResolvedValue(undefined);
    useBackup.setState({ backups: [], schedules: [], problem: null, running: null, picked: null, failure: null, restored: null, tab: "full" });
    connectTo(mysql);
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
  });

  it("calls a backup that was read back complete, not verified", async () => {
    // Act
    await render();

    // Assert
    expect(host.querySelector("td .chip")!.textContent).toBe("complete");
  });

  it("warns that a failed replacement is left partly restored", async () => {
    // Arrange
    await render();

    // Act
    await chooseReplace();

    // Assert
    expect(host.textContent).toContain("is left partly restored");
  });

  it("asks for confirmation before replacing", async () => {
    // Arrange
    await render();
    await chooseReplace();

    // Act
    await click("Start restore");

    // Assert
    expect(restoreBackup).not.toHaveBeenCalled();
  });
});

describe("BackupScreen of a SQL Server connection", () => {
  const sqlServer: Profile = { ...connection, engine: "sqlserver" };
  const onServer: Backup = { ...backup, path: "/var/backups/shop.bak" };

  beforeEach(() => {
    backUp.mockReset().mockResolvedValue(onServer);
    restoreBackup.mockReset().mockResolvedValue(undefined);
    listBackups.mockReset().mockResolvedValue({ ...listing, backups: [onServer] });
    setBackupSchedule.mockReset().mockResolvedValue(undefined);
    checkBackupTools.mockReset().mockResolvedValue(undefined);
    useBackup.setState({ backups: [], schedules: [], problem: null, running: null, picked: null, failure: null, restored: null, tab: "full" });
    connectTo(sqlServer);
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
  });

  it("shows where on the server a backup is", async () => {
    // Act
    await render();

    // Assert
    expect(host.querySelector("tbody")!.textContent).toContain("/var/backups/shop.bak");
  });

  it("offers no folder of this computer", async () => {
    // Act
    await render();

    // Assert
    expect(host.querySelector('input[aria-label="Save to"]')).toBeNull();
  });

  it("offers no password for the file", async () => {
    // Act
    await render();

    // Assert
    expect(host.textContent).not.toContain("Encrypt with a password");
  });

  it("backs up all of the database, unencrypted", async () => {
    // Arrange
    await render();

    // Act
    await click("Back up shop");

    // Assert
    expect(backUp).toHaveBeenCalledWith("c", "shop", "full", true, null);
  });

  it("keeps every scheduled backup", async () => {
    // Arrange
    await render();

    // Act
    await type(repeat(), "daily");

    // Assert
    expect(setBackupSchedule).toHaveBeenCalledWith("c", { database: "shop", repeat: "daily", keep: null, compress: true });
  });

  it("restores a file of the server by its path", async () => {
    // Arrange
    await render();
    await click("Restore from a server file…");
    await type(host.querySelector<HTMLInputElement>("form input")!, " /var/backups/old.bak ");
    await click("Continue");

    // Act
    await click("Start restore");

    // Assert
    expect(restoreBackup).toHaveBeenCalledWith("c", { kind: "server", path: "/var/backups/old.bak" }, { kind: "new", database: "shop_restored" }, null);
  });

  it("asks for confirmation before replacing", async () => {
    // Arrange
    await render();
    await chooseReplace();

    // Act
    await click("Start restore");

    // Assert
    expect(restoreBackup).not.toHaveBeenCalled();
  });
});
