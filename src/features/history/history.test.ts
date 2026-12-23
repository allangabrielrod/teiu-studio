import { describe, expect, it, vi } from "vitest";
import type { HistoryEntry } from "../../ipc";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { filterHistory, formatWhen } = await import("./history");

const entry = (connectionId: string, sql: string): HistoryEntry => ({
  id: sql, connectionId, connectionName: connectionId, sql, startedAt: 0, durationMs: 1,
});
const entries = [entry("a", "SELECT * FROM orders"), entry("b", "SELECT 1")];

describe("filterHistory", () => {
  it("searches the query text without regard to case", () => {
    // Act
    const found = filterHistory(entries, "Orders", "");

    // Assert
    expect(found).toEqual([entries[0]]);
  });

  it("keeps only the picked connection", () => {
    // Act
    const found = filterHistory(entries, "", "b");

    // Assert
    expect(found).toEqual([entries[1]]);
  });
});

describe("formatWhen", () => {
  const now = new Date(2026, 11, 22, 15, 0).getTime();

  it("shows the time for a run of today", () => {
    // Act
    const when = formatWhen(new Date(2026, 11, 22, 14, 2).getTime(), now, "en-US", "yesterday");

    // Assert
    expect(when).toBe("14:02");
  });

  it("names the day before", () => {
    // Act
    const when = formatWhen(new Date(2026, 11, 21, 23, 59).getTime(), now, "en-US", "yesterday");

    // Assert
    expect(when).toBe("yesterday");
  });

  it("shows the date of an older run", () => {
    // Act
    const when = formatWhen(new Date(2026, 11, 1, 9, 0).getTime(), now, "en-US", "yesterday");

    // Assert
    expect(when).toBe("12/1/2026");
  });
});
