import { beforeEach, describe, expect, it, vi } from "vitest";

const checkUpdate = vi.fn();
const downloadUpdate = vi.fn();
const cancelUpdateDownload = vi.fn(async () => {});
const installUpdateOnQuit = vi.fn(async () => {});
const installUpdateAndRestart = vi.fn(async () => {});
const saveSession = vi.fn(async (_session: unknown) => {});
const clearSession = vi.fn(async () => {});
vi.mock("../../ipc", () => ({
  api: { checkUpdate, downloadUpdate, cancelUpdateDownload, installUpdateOnQuit, installUpdateAndRestart, saveSession, clearSession },
  toDbError: (e: unknown) => (typeof e === "object" ? e : { kind: "other", message: String(e) }),
}));
const storage = new Map<string, string>();
vi.stubGlobal("localStorage", { getItem: (k: string) => storage.get(k) ?? null, setItem: (k: string, v: string) => storage.set(k, v) });

const { useUpdate } = await import("./store");
const { useApp } = await import("../../app/store");
const { defaults, usePreferences } = await import("../settings/preferences");

const found = { version: "0.6.0", currentVersion: "0.5.0", notes: null, size: null };
const state = () => useUpdate.getState();

beforeEach(() => {
  vi.clearAllMocks();
  storage.clear();
  state().show(false);
  useUpdate.setState({ status: "idle", info: null, progress: null, failure: null, lastCheck: null, skipped: null });
  usePreferences.setState({ values: defaults });
  checkUpdate.mockResolvedValue(found);
  downloadUpdate.mockResolvedValue(true);
});

describe("check", () => {
  it("offers a newer version", async () => {
    // Act
    await state().check(false);

    // Assert
    expect(state().status).toBe("available");
  });

  it("says the app is up to date when there is none", async () => {
    // Arrange
    checkUpdate.mockResolvedValue(null);

    // Act
    await state().check(true);

    // Assert
    expect(state().status).toBe("current");
  });

  it("remembers when it last succeeded", async () => {
    // Act
    await state().check(false);

    // Assert
    expect(Number(storage.get("teiu-update-checked"))).toBe(state().lastCheck);
  });

  it("says nothing when an automatic check fails", async () => {
    // Arrange
    checkUpdate.mockRejectedValue("offline");

    // Act
    await state().check(false);

    // Assert
    expect(state().status).toBe("idle");
  });

  it("shows the failure of a manual check", async () => {
    // Arrange
    checkUpdate.mockRejectedValue("offline");

    // Act
    await state().check(true);

    // Assert
    expect(state().failure?.during).toBe("check");
  });

  it("downloads by itself when asked to", async () => {
    // Arrange
    usePreferences.setState({ values: { ...defaults, autoUpdateDownload: true } });

    // Act
    await state().check(false);

    // Assert
    expect(state().status).toBe("ready");
  });

  it("never installs a background download by itself", async () => {
    // Arrange
    usePreferences.setState({ values: { ...defaults, autoUpdateDownload: true } });

    // Act
    await state().check(false);

    // Assert
    expect([installUpdateAndRestart.mock.calls.length, installUpdateOnQuit.mock.calls.length]).toEqual([0, 0]);
  });

  it("leaves a downloaded update as it is", async () => {
    // Arrange
    useUpdate.setState({ status: "ready", info: found });

    // Act
    await state().check(true);

    // Assert
    expect(checkUpdate).not.toHaveBeenCalled();
  });
});

describe("a skipped version", () => {
  it("is stored", async () => {
    // Arrange
    await state().check(false);

    // Act
    state().skip();

    // Assert
    expect(storage.get("teiu-update-skipped")).toBe("0.6.0");
  });

  it("is not offered by an automatic check", async () => {
    // Arrange
    useUpdate.setState({ skipped: "0.6.0" });

    // Act
    await state().check(false);

    // Assert
    expect(state().status).toBe("idle");
  });

  it("is offered again when the user checks", async () => {
    // Arrange
    useUpdate.setState({ skipped: "0.6.0" });

    // Act
    await state().check(true);

    // Assert
    expect(state().status).toBe("available");
  });

  it("does not hide a later one", async () => {
    // Arrange
    useUpdate.setState({ skipped: "0.6.0" });
    checkUpdate.mockResolvedValue({ ...found, version: "0.7.0" });

    // Act
    await state().check(false);

    // Assert
    expect(state().status).toBe("available");
  });
});

describe("download", () => {
  beforeEach(() => useUpdate.setState({ status: "available", info: found }));

  it("becomes ready to install", async () => {
    // Act
    await state().download();

    // Assert
    expect(state().status).toBe("ready");
  });

  it("goes back to available when cancelled", async () => {
    // Arrange
    downloadUpdate.mockResolvedValue(false);

    // Act
    await state().download();

    // Assert
    expect(state().status).toBe("available");
  });

  it("shows how far it is", async () => {
    // Arrange
    downloadUpdate.mockImplementation(async (report) => {
      report({ received: 5, total: 10 });
      return new Promise(() => {});
    });

    // Act
    void state().download();

    // Assert
    expect(state().progress).toEqual({ received: 5, total: 10 });
  });

  it("reports its failure", async () => {
    // Arrange
    downloadUpdate.mockRejectedValue("broken");

    // Act
    await state().download();

    // Assert
    expect(state().failure?.during).toBe("download");
  });

  it("is tried again after a failure", async () => {
    // Arrange
    downloadUpdate.mockRejectedValueOnce("broken");
    await state().download();

    // Act
    await state().retry();

    // Assert
    expect(state().status).toBe("ready");
  });
});

describe("installing", () => {
  beforeEach(() => useUpdate.setState({ status: "ready", info: found }));

  it("saves the tabs before restarting", async () => {
    // Act
    await state().restart();

    // Assert
    expect(saveSession.mock.invocationCallOrder[0]).toBeLessThan(installUpdateAndRestart.mock.invocationCallOrder[0]);
  });

  it("does not restart when the tabs cannot be saved", async () => {
    // Arrange
    saveSession.mockRejectedValueOnce("disk full");

    // Act
    await state().restart();

    // Assert
    expect(installUpdateAndRestart).not.toHaveBeenCalled();
  });

  it("stays ready when the password prompt is closed", async () => {
    // Arrange
    installUpdateAndRestart.mockRejectedValueOnce({ kind: "cancelled", message: "cancelled" });

    // Act
    await state().restart();

    // Assert
    expect(state().status).toBe("ready");
  });

  it("forgets the saved tabs when the installation fails", async () => {
    // Arrange
    installUpdateAndRestart.mockRejectedValueOnce("broken");

    // Act
    await state().restart();

    // Assert
    expect(clearSession).toHaveBeenCalled();
  });

  it("can wait until the app is quit", async () => {
    // Act
    await state().installOnQuit();

    // Assert
    expect(state().status).toBe("onQuit");
  });

  it("keeps saving the tabs while it waits", async () => {
    // Arrange
    await state().installOnQuit();

    // Act
    useApp.getState().setSql(1, "select 1");

    // Assert
    expect(saveSession).toHaveBeenLastCalledWith(expect.objectContaining({ tabs: [expect.objectContaining({ sql: "select 1" })] }));
  });
});
