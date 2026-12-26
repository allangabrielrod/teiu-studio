// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../../ipc";

const api = {
  listDumpTables: vi.fn(),
  previewSqlDump: vi.fn(),
  chooseDumpFile: vi.fn(),
  exportSqlDump: vi.fn(),
  backupToolOffer: vi.fn(),
  listDownloadedTools: vi.fn(),
  downloadBackupTools: vi.fn(),
  removeDownloadedTools: vi.fn(),
  cancelDownload: vi.fn(),
  listBackups: vi.fn(),
  checkBackupTools: vi.fn(),
  treeChildren: vi.fn(async () => [{ label: "shop" }]),
  completion: vi.fn(async () => []),
  setWritable: vi.fn(),
};
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useBackup } = await import("./backup");
const { useTools } = await import("./tools");
const { BackupScreen } = await import("./BackupScreen");

const connection: Profile = {
  id: "c", name: "live", host: "localhost", port: 5432, database: "shop", user: "u",
  ssl: "off", environment: "development", readOnly: false,
};
const offer = { id: "postgres-17.12.0", version: "17.12.0", tools: ["pg_dump", "pg_restore"], size: 90_000_000, origin: "github.com/theseus-rs/postgresql-binaries" };

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<BackupScreen />));
const button = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!;
const click = (name: string) => act(async () => button(name).click());
const box = (label: string) => host.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)!;

beforeEach(async () => {
  vi.clearAllMocks();
  api.listBackups.mockResolvedValue({ folder: "/b", backups: [], schedules: [] });
  api.checkBackupTools.mockResolvedValue(undefined);
  api.listDownloadedTools.mockResolvedValue([]);
  api.backupToolOffer.mockResolvedValue(offer);
  api.listDumpTables.mockResolvedValue([
    { schema: "public", name: "customers", rows: 4 },
    { schema: "public", name: "orders", rows: 9 },
  ]);
  api.previewSqlDump.mockResolvedValue("-- preview");
  api.chooseDumpFile.mockResolvedValue("token");
  api.exportSqlDump.mockResolvedValue(undefined);
  api.cancelDownload.mockResolvedValue(undefined);
  useApp.setState({ connections: [connection], activeId: "c", connected: { c: true }, writable: {}, databases: {}, completion: {} });
  useBackup.setState({ tab: "dump", only: null, running: null, failure: null, problem: null, picked: null });
  useTools.setState({ installed: [], offer: null, downloading: null, failure: null });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("SQL dump tab", () => {
  it("highlights the preview as SQL", async () => {
    // Arrange
    api.previewSqlDump.mockResolvedValue("CREATE TABLE t ();");
    vi.useFakeTimers();
    await render();

    // Act
    await act(() => vi.runAllTimersAsync());
    vi.useRealTimers();

    // Assert
    expect(host.querySelector(".dump-preview .k")?.textContent).toBe("CREATE");
  });

  it("exports every table with its structure and data", async () => {
    // Arrange
    await render();

    // Act
    await click("Export dump");

    // Assert
    expect(api.exportSqlDump.mock.calls[0][2]).toEqual([
      { schema: "public", name: "customers", structure: true, data: true },
      { schema: "public", name: "orders", structure: true, data: true },
    ]);
  });

  it("writes nothing when the save dialog is dismissed", async () => {
    // Arrange
    api.chooseDumpFile.mockResolvedValue(null);
    await render();

    // Act
    await click("Export dump");

    // Assert
    expect(api.exportSqlDump).not.toHaveBeenCalled();
  });

  it("asks for a table when none is selected", async () => {
    // Arrange
    await render();

    // Act
    for (const name of ["customers", "orders"]) {
      await act(async () => box(`Structure of ${name}`).click());
      await act(async () => box(`Data of ${name}`).click());
    }

    // Assert
    expect(host.querySelector('[role="alert"]')?.textContent).toBe("Select at least one table.");
  });

  it("keeps the options when every table is selected again", async () => {
    // Arrange
    useBackup.setState({ only: { connectionId: "c", database: "shop", schema: "public", name: "orders" } });
    await render();
    const owners = () => [...host.querySelectorAll("label")].find((l) => l.textContent === "Include owners and permissions")!.querySelector("input")!;
    await act(async () => owners().click());

    // Act
    await click("Select all");

    // Assert
    expect(owners().checked).toBe(true);
  });

  it("starts with only the table picked in the object tree", async () => {
    // Arrange
    useBackup.setState({ only: { connectionId: "c", database: "shop", schema: "public", name: "orders" } });

    // Act
    await render();

    // Assert
    expect([box("Data of customers").checked, box("Data of orders").checked]).toEqual([false, true]);
  });
});

describe("the tabs", () => {
  it("lists the SQL dump first", async () => {
    // Act
    await render();

    // Assert
    expect([...host.querySelectorAll(".dump-tabs button")].map((b) => b.textContent)).toEqual(["SQL dump", "Full backups"]);
  });

  it("keeps the downloaded tools off the SQL dump", async () => {
    // Arrange
    api.listDownloadedTools.mockResolvedValue([{ id: "postgres-17.12.0", size: 10 }]);

    // Act
    await render();

    // Assert
    expect(host.querySelector('[aria-label="Downloaded tools"]')).toBeNull();
  });

  it("offers the missing tools on the SQL dump in one notice", async () => {
    // Arrange
    api.checkBackupTools.mockRejectedValue({ kind: "other", message: "{0} was not found on this computer" });

    // Act
    await render();

    // Assert
    expect([host.querySelectorAll('[role="alert"]').length, !!host.querySelector('.tool-download [role="alert"]')]).toEqual([1, true]);
  });

  it("asks for no preview while the tools are missing", async () => {
    // Arrange
    api.checkBackupTools.mockRejectedValue({ kind: "other", message: "{0} was not found on this computer" });
    vi.useFakeTimers();
    await render();

    // Act
    await act(() => vi.runAllTimersAsync());
    vi.useRealTimers();

    // Assert
    expect(api.previewSqlDump).not.toHaveBeenCalled();
  });

  it("reads the preview once the tools are there", async () => {
    // Arrange
    api.checkBackupTools.mockRejectedValue({ kind: "other", message: "{0} was not found on this computer" });
    vi.useFakeTimers();
    await render();

    // Act
    await act(async () => useBackup.setState({ problem: null }));
    await act(() => vi.runAllTimersAsync());
    vi.useRealTimers();

    // Assert
    expect(api.previewSqlDump).toHaveBeenCalled();
  });
});

describe("downloading the tools", () => {
  beforeEach(() => {
    useBackup.setState({ tab: "full" });
    api.checkBackupTools.mockRejectedValue({ kind: "other", message: "{0} was not found on this computer" });
  });

  it("puts the problem and the offer in one notice", async () => {
    // Act
    await render();

    // Assert
    expect([host.querySelectorAll('[role="alert"]').length, !!host.querySelector('.tool-download [role="alert"]')]).toEqual([1, true]);
  });

  it("downloads nothing until asked", async () => {
    // Act
    await render();

    // Assert
    expect(api.downloadBackupTools).not.toHaveBeenCalled();
  });

  it("downloads what was offered when asked", async () => {
    // Arrange
    api.downloadBackupTools.mockResolvedValue(undefined);
    await render();

    // Act
    await click("Download");

    // Assert
    expect(api.downloadBackupTools.mock.calls[0][0]).toBe("postgres-17.12.0");
  });

  it("can cancel a download that is running", async () => {
    // Arrange
    api.downloadBackupTools.mockReturnValue(new Promise(() => {}));
    await render();
    await click("Download");

    // Act
    await click("Cancel");

    // Assert
    expect(api.cancelDownload).toHaveBeenCalled();
  });

  it("removes downloaded tools", async () => {
    // Arrange
    api.listDownloadedTools.mockResolvedValue([{ id: "postgres-17.12.0", size: 10 }]);
    await render();

    // Act
    await click("Remove");

    // Assert
    expect(api.removeDownloadedTools).toHaveBeenCalledWith("postgres-17.12.0");
  });
});
