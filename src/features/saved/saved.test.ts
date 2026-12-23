import { describe, expect, it, vi } from "vitest";
import type { SavedQuery } from "../../ipc";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { filterSaved, formatLastRun } = await import("./saved");

const query = (name: string, sql: string, folder = ""): SavedQuery => ({
  id: name, name, folder, sql, connectionId: "c", connectionName: "shop_dev", favorite: false, lastRunAt: null,
});
const queries = [query("Paid orders", "SELECT * FROM orders", "Reports"), query("Table sizes", "SELECT pg_size_pretty(1)")];
const names = (list: SavedQuery[]) => list.map((q) => q.name);

describe("filterSaved", () => {
  it("finds a query by its name, ignoring case", () => {
    // Act
    const found = filterSaved(queries, "PAID", null);

    // Assert
    expect(names(found)).toEqual(["Paid orders"]);
  });

  it("finds a query by its SQL", () => {
    // Act
    const found = filterSaved(queries, "pg_size", null);

    // Assert
    expect(names(found)).toEqual(["Table sizes"]);
  });

  it("keeps only the queries of the chosen folder", () => {
    // Act
    const found = filterSaved(queries, "", "Reports");

    // Assert
    expect(names(found)).toEqual(["Paid orders"]);
  });
});

describe("formatLastRun", () => {
  const t = (key: string) => key;
  const now = new Date(2026, 11, 23, 15).getTime();
  const on = (day: number) => formatLastRun(new Date(2026, 11, day, 9).getTime(), now, "en-US", t);

  it("says a query never ran", () => {
    // Act
    const label = formatLastRun(null, now, "en-US", t);

    // Assert
    expect(label).toBe("never");
  });

  it("says today for a run of the same day", () => {
    // Act
    const label = on(23);

    // Assert
    expect(label).toBe("today");
  });

  it("says yesterday for a run of the day before", () => {
    // Act
    const label = on(22);

    // Assert
    expect(label).toBe("yesterday");
  });

  it("says this week for a run in the last seven days", () => {
    // Act
    const label = on(17);

    // Assert
    expect(label).toBe("this week");
  });

  it("shows the date of an older run", () => {
    // Act
    const label = on(16);

    // Assert
    expect(label).toBe("12/16/2026");
  });
});
