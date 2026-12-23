import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BackupSchedule } from "../../ipc";

const listBackups = vi.fn();
const runScheduledBackup = vi.fn();
const completion = vi.fn(async () => []);
vi.mock("../../ipc", () => ({
  api: { listBackups, runScheduledBackup, completion },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { nextRun } = await import("./schedule");
const { useBackup } = await import("./backup");
const { useApp } = await import("../../app/store");

/** A local time in June 2026. */
const june = (day: number, hour: number) => new Date(2026, 5, day, hour).getTime();
const daily: BackupSchedule = { connectionId: "c", database: "shop", repeat: "daily", keep: 7, compress: true, since: june(1, 10), lastRun: null };
const schedules = (...list: BackupSchedule[]) => listBackups.mockResolvedValue({ folder: "/b", backups: [], schedules: list });

beforeEach(() => {
  runScheduledBackup.mockReset().mockResolvedValue({ check: "verified" });
  listBackups.mockReset();
  schedules(daily);
  useBackup.setState({ backups: [], schedules: [], running: null });
  useApp.setState({ toast: "", language: "en-US", connections: [] });
});

describe("nextRun", () => {
  it("is the next 02:00 after the schedule is turned on", () => {
    // Act
    const next = nextRun(daily);

    // Assert
    expect(next).toBe(june(2, 2));
  });

  it("is the same day when turned on before 02:00", () => {
    // Act
    const next = nextRun({ ...daily, since: june(1, 1) });

    // Assert
    expect(next).toBe(june(1, 2));
  });

  it("is the day after the last daily run", () => {
    // Act
    const next = nextRun({ ...daily, lastRun: june(5, 15) });

    // Assert
    expect(next).toBe(june(6, 2));
  });

  it("is a week after the last weekly run", () => {
    // Act
    const next = nextRun({ ...daily, repeat: "weekly", lastRun: june(5, 2) });

    // Assert
    expect(next).toBe(june(12, 2));
  });
});

describe("runDue", () => {
  it("does not run a backup before its time", async () => {
    // Act
    await useBackup.getState().runDue(june(2, 1));

    // Assert
    expect(runScheduledBackup).not.toHaveBeenCalled();
  });

  it("runs a backup that is due", async () => {
    // Act
    await useBackup.getState().runDue(june(2, 2));

    // Assert
    expect(runScheduledBackup).toHaveBeenCalledWith("c");
  });

  it("runs a backup missed for several days only once", async () => {
    // Act
    await useBackup.getState().runDue(june(20, 9));

    // Assert
    expect(runScheduledBackup).toHaveBeenCalledTimes(1);
  });

  it("waits while another backup or restore runs", async () => {
    // Arrange
    useBackup.setState({ running: "restore" });

    // Act
    await useBackup.getState().runDue(june(2, 2));

    // Assert
    expect(runScheduledBackup).not.toHaveBeenCalled();
  });

  it("does not start a backup twice when checked twice at once", async () => {
    // Act
    await Promise.all([useBackup.getState().runDue(june(2, 2)), useBackup.getState().runDue(june(2, 2))]);

    // Assert
    expect(runScheduledBackup).toHaveBeenCalledTimes(1);
  });

  it("says when a scheduled backup fails", async () => {
    // Arrange
    useApp.setState({ connections: [{ id: "c", name: "live" } as never] });
    runScheduledBackup.mockRejectedValue({ kind: "connection", message: "Could not connect" });

    // Act
    await useBackup.getState().runDue(june(2, 2));

    // Assert
    expect(useApp.getState().toast).toBe("The scheduled backup of live failed");
  });

  it("says nothing when the backend is busy", async () => {
    // Arrange
    runScheduledBackup.mockRejectedValue({ kind: "busy", message: "A backup or restore is already running" });

    // Act
    await useBackup.getState().runDue(june(2, 2));

    // Assert
    expect(useApp.getState().toast).toBe("");
  });
});
