import { describe, expect, it } from "vitest";
import type { Backup, Profile, SavedQuery, StatsSnapshot } from "../../ipc";
import { formatLastUsed, lastVerified, recentConnections, recentQueries, slowQueries, staleBackups } from "./home";

const NOW = new Date(2026, 11, 23, 15, 0).getTime();
const DAY = 24 * 60 * 60_000;

const connection = (id: string): Profile => ({
  id, name: id, host: "localhost", port: 5432, database: "shop", user: "u", ssl: "off", environment: "development", readOnly: false,
});
const backup = (change: Partial<Backup>): Backup => ({
  id: "1", connectionId: "a", database: "shop", contents: "full", createdAt: NOW, path: "/b.dump", size: 10, encrypted: false, check: "verified", scheduled: false, ...change,
});
const query = (id: string, lastRunAt: number | null): SavedQuery => ({
  id, name: id, folder: "", connectionId: "a", connectionName: "a", sql: "SELECT 1", favorite: false, lastRunAt,
});
const stats = (totalMs: number): StatsSnapshot => ({
  status: "ready", hidden: 0, connections: 1, maxConnections: 100,
  statements: [{ id: "s", calls: 1, totalMs, maxMs: totalMs, rows: 1, query: "SELECT 1" }],
});

describe("recentConnections", () => {
  it("puts the last used connection first", () => {
    // Act
    const found = recentConnections([connection("a"), connection("b")], { a: 1, b: 2 });

    // Assert
    expect(found.map((c) => c.id)).toEqual(["b", "a"]);
  });

  it("shows four connections at most", () => {
    // Act
    const found = recentConnections(["a", "b", "c", "d", "e"].map(connection), {});

    // Assert
    expect(found).toHaveLength(4);
  });
});

describe("recentQueries", () => {
  it("puts the last run query first", () => {
    // Act
    const found = recentQueries([query("old", 1), query("new", 2), query("never", null)]);

    // Assert
    expect(found.map((q) => q.id)).toEqual(["new", "old", "never"]);
  });

  it("puts the newest of the queries never run first", () => {
    // Act
    const found = recentQueries([query("older", null), query("newer", null)]);

    // Assert
    expect(found.map((q) => q.id)).toEqual(["newer", "older"]);
  });
});

describe("formatLastUsed", () => {
  it("gives the time of day for today", () => {
    // Act
    const text = formatLastUsed(new Date(2026, 11, 23, 14, 2).getTime(), NOW, "pt-BR", (key) => key);

    // Assert
    expect(text).toBe("14:02");
  });

  it("says yesterday", () => {
    // Act
    const text = formatLastUsed(NOW - DAY, NOW, "en-US", (key) => key);

    // Assert
    expect(text).toBe("yesterday");
  });

  it("gives the date for older days", () => {
    // Act
    const text = formatLastUsed(NOW - 4 * DAY, NOW, "en-US", (key) => key);

    // Assert
    expect(text).toBe("Dec 19");
  });
});

describe("staleBackups", () => {
  it("reports a database whose newest backup is older than three days", () => {
    // Act
    const found = staleBackups([backup({ createdAt: NOW - 4 * DAY })], [connection("a")], NOW);

    // Assert
    expect(found.map((b) => b.database)).toEqual(["shop"]);
  });

  it("leaves out a database backed up in the past three days", () => {
    // Act
    const found = staleBackups([backup({ createdAt: NOW - DAY }), backup({ createdAt: NOW - 9 * DAY })], [connection("a")], NOW);

    // Assert
    expect(found).toEqual([]);
  });

  it("does not count a failed backup as recent", () => {
    // Act
    const found = staleBackups(
      [backup({ path: "", check: "failed" }), backup({ createdAt: NOW - 4 * DAY })],
      [connection("a")],
      NOW,
    );

    // Assert
    expect(found).toHaveLength(1);
  });

  it("leaves out backups of deleted connections", () => {
    // Act
    const found = staleBackups([backup({ createdAt: NOW - 4 * DAY })], [], NOW);

    // Assert
    expect(found).toEqual([]);
  });
});

describe("lastVerified", () => {
  it("picks the newest verified backup", () => {
    // Act
    const found = lastVerified(
      [backup({ id: "old", createdAt: 1 }), backup({ id: "new", createdAt: 2 }), backup({ id: "unchecked", createdAt: 3, check: "notVerified" })],
      [connection("a")],
    );

    // Assert
    expect(found?.id).toBe("new");
  });
});

describe("slowQueries", () => {
  it("counts the slow statements of the profiled database", () => {
    // Act
    const found = slowQueries("a/localhost:5432/other", stats(64), [connection("a")]);

    // Assert
    expect(found).toMatchObject({ connectionId: "a", database: "other", count: 1 });
  });

  it("reports nothing when no statement is slow", () => {
    // Act
    const found = slowQueries("a/localhost:5432/shop", stats(10), [connection("a")]);

    // Assert
    expect(found).toBeNull();
  });

  it("reports nothing for a connection that moved to another server", () => {
    // Act
    const found = slowQueries("a/elsewhere:5432/shop", stats(64), [connection("a")]);

    // Assert
    expect(found).toBeNull();
  });
});
