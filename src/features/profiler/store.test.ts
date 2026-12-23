import { beforeEach, describe, expect, it, vi } from "vitest";
import type { StatsSnapshot } from "../../ipc";

const snapshot = vi.fn();
vi.mock("../../ipc", () => ({
  api: { profileSnapshot: (id: string) => snapshot(id) },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));

const { POLL_MS, useProfiler } = await import("./store");

const ready = (calls: number): StatsSnapshot => ({
  status: "ready",
  statements: [{ id: "a", calls, totalMs: calls * 2, maxMs: 2, rows: calls, query: "SELECT 1" }],
  hidden: 0,
  connections: 1,
  maxConnections: 100,
});
const poll = () => useProfiler.getState().poll("c");

describe("profiler store", () => {
  beforeEach(() => {
    vi.useFakeTimers({ now: 0 });
    snapshot.mockReset();
    useProfiler.getState().watch("");
    useProfiler.getState().watch("target");
  });

  it("samples what ran between two snapshots", async () => {
    // Arrange
    snapshot.mockResolvedValueOnce(ready(1)).mockResolvedValueOnce(ready(4));
    await poll();
    vi.advanceTimersByTime(POLL_MS);

    // Act
    await poll();

    // Assert
    expect(useProfiler.getState().samples).toMatchObject([{ calls: 3, spanMs: POLL_MS }]);
  });

  it("does not sample across a long gap", async () => {
    // Arrange
    snapshot.mockResolvedValueOnce(ready(1)).mockResolvedValueOnce(ready(4));
    await poll();
    vi.advanceTimersByTime(POLL_MS * 10);

    // Act
    await poll();

    // Assert
    expect(useProfiler.getState().samples).toEqual([]);
  });

  it("does not sample what ran during a pause", async () => {
    // Arrange
    snapshot.mockResolvedValueOnce(ready(1)).mockResolvedValueOnce(ready(4));
    await poll();
    useProfiler.getState().setPaused(true);
    useProfiler.getState().setPaused(false);
    vi.advanceTimersByTime(POLL_MS);

    // Act
    await poll();

    // Assert
    expect(useProfiler.getState().samples).toEqual([]);
  });

  it("ignores a snapshot that arrives for another target", async () => {
    // Arrange
    snapshot.mockImplementation(async () => {
      useProfiler.getState().watch("other");
      return ready(1);
    });

    // Act
    await poll();

    // Assert
    expect(useProfiler.getState().snapshot).toBeNull();
  });

  it("keeps a recording between the snapshots of Record and Stop", async () => {
    // Arrange
    snapshot.mockResolvedValueOnce(ready(1)).mockResolvedValueOnce(ready(4));
    await useProfiler.getState().record("c");

    // Act
    await useProfiler.getState().stop("c");

    // Assert
    expect(useProfiler.getState().recording).toMatchObject({
      start: { data: { statements: [{ calls: 1 }] } },
      end: { data: { statements: [{ calls: 4 }] } },
    });
  });

  it("goes on recording when Stop cannot take a snapshot", async () => {
    // Arrange
    snapshot.mockResolvedValueOnce(ready(1)).mockRejectedValueOnce("lost");
    await useProfiler.getState().record("c");

    // Act
    await useProfiler.getState().stop("c");

    // Assert
    expect(useProfiler.getState().recording?.end).toBeNull();
  });
});
