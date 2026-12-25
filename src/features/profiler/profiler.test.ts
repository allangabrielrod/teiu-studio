import { describe, expect, it } from "vitest";
import type { StatementStats } from "../../ipc";
import { explainable, lastMinute, minuteMeans, sample, since, slowCount, slowMinutes, slowest, runnable } from "./profiler";

const statement = (id: string, calls: number, totalMs: number): StatementStats => ({
  id, calls, totalMs, maxMs: 0, rows: calls, query: id,
});

describe("since", () => {
  it("subtracts what was already counted", () => {
    // Arrange
    const before = [statement("a", 2, 10)];
    const after = [statement("a", 5, 40)];

    // Act
    const done = since(before, after);

    // Assert
    expect(done).toMatchObject([{ calls: 3, totalMs: 30, rows: 3 }]);
  });

  it("leaves out statements that did not run again", () => {
    // Arrange
    const statements = [statement("a", 2, 10)];

    // Act
    const done = since(statements, statements);

    // Assert
    expect(done).toEqual([]);
  });

  it("takes all of a statement seen for the first time", () => {
    // Act
    const done = since([], [statement("a", 2, 10)]);

    // Assert
    expect(done).toMatchObject([{ calls: 2, totalMs: 10 }]);
  });

  it("takes all of a statement counted anew after a reset", () => {
    // Arrange
    const before = [statement("a", 9, 90)];

    // Act
    const done = since(before, [statement("a", 1, 5)]);

    // Assert
    expect(done).toMatchObject([{ calls: 1, totalMs: 5 }]);
  });
});

describe("sample", () => {
  it("adds up what every statement did", () => {
    // Act
    const taken = sample([], [statement("a", 1, 5), statement("b", 2, 7)], 100, 10);

    // Assert
    expect(taken).toEqual({ at: 100, spanMs: 10, calls: 3, totalMs: 12 });
  });
});

describe("lastMinute", () => {
  it("scales the calls to a minute", () => {
    // Act
    const figures = lastMinute([{ at: 0, spanMs: 10_000, calls: 5, totalMs: 50 }], 0);

    // Assert
    expect(figures?.perMinute).toBe(30);
  });

  it("averages latency over the calls", () => {
    // Arrange
    const samples = [
      { at: 0, spanMs: 10_000, calls: 3, totalMs: 30 },
      { at: 0, spanMs: 10_000, calls: 1, totalMs: 50 },
    ];

    // Act
    const figures = lastMinute(samples, 0);

    // Assert
    expect(figures?.meanMs).toBe(20);
  });

  it("ignores samples older than a minute", () => {
    // Act
    const figures = lastMinute([{ at: 0, spanMs: 10_000, calls: 5, totalMs: 50 }], 60_000);

    // Assert
    expect(figures).toBeNull();
  });

  it("has no latency when nothing ran", () => {
    // Act
    const figures = lastMinute([{ at: 0, spanMs: 10_000, calls: 0, totalMs: 0 }], 0);

    // Assert
    expect(figures?.meanMs).toBeNull();
  });
});

describe("minuteMeans", () => {
  it("puts each sample in its minute, the newest last", () => {
    // Arrange
    const samples = [{ at: 0, spanMs: 10_000, calls: 2, totalMs: 20 }];

    // Act
    const means = minuteMeans(samples, 61_000);

    // Assert
    expect(means.slice(-2)).toEqual([10, null]);
  });

  it("covers 24 minutes", () => {
    // Act
    const means = minuteMeans([], 0);

    // Assert
    expect(means).toHaveLength(24);
  });
});

describe("slowest queries", () => {
  it("orders statements by their mean time", () => {
    // Act
    const ordered = slowest([statement("quick", 10, 10), statement("slow", 1, 9)]);

    // Assert
    expect(ordered.map((s) => s.id)).toEqual(["slow", "quick"]);
  });

  it("counts as slow only a mean above 40 ms", () => {
    // Act
    const count = slowCount([statement("at", 1, 40), statement("above", 1, 41)]);

    // Assert
    expect(count).toBe(1);
  });
});

describe("explainable", () => {
  it("takes a query as it is", () => {
    // Act
    const kind = explainable("/* note */ SELECT now()");

    // Assert
    expect(kind).toBe("ready");
  });

  it("asks for values where the statistics left placeholders", () => {
    // Act
    const kind = explainable("SELECT * FROM t WHERE id = $1");

    // Assert
    expect(kind).toBe("needsValues");
  });

  it("refuses a utility statement", () => {
    // Act
    const kind = explainable("BEGIN");

    // Assert
    expect(kind).toBeNull();
  });

  it("refuses a statement that was cut", () => {
    // Act
    const kind = explainable("SELECT 'abc…");

    // Assert
    expect(kind).toBeNull();
  });
});

describe("slowMinutes", () => {
  it("counts back from the newest minute", () => {
    // Act
    const slow = slowMinutes([90, 10, 50]);

    // Assert
    expect(slow).toEqual([2, 0]);
  });

  it("leaves out minutes at the threshold or with nothing measured", () => {
    // Act
    const slow = slowMinutes([40, null]);

    // Assert
    expect(slow).toEqual([]);
  });
});

describe("explainable with MySQL digests", () => {
  it("asks for values where the digest has a question mark", () => {
    // Act
    const kind = explainable("SELECT * FROM `t` WHERE `id` = ?", "mysql");

    // Assert
    expect(kind).toBe("needsValues");
  });

  it("asks for values where the digest folded a list", () => {
    // Act
    const kind = explainable("SELECT * FROM `t` WHERE `id` IN (...)", "mysql");

    // Assert
    expect(kind).toBe("needsValues");
  });

  it("refuses a digest the server cut", () => {
    // Act
    const kind = explainable("SELECT `a` , `b` ...", "mysql");

    // Assert
    expect(kind).toBeNull();
  });
});

describe("runnable", () => {
  it("removes the space MySQL puts before a function's parenthesis", () => {
    // Act
    const sql = runnable("SELECT COUNT ( * ) FROM `t`", "mysql");

    // Assert
    expect(sql).toBe("SELECT COUNT( * ) FROM `t`");
  });

  it("leaves a PostgreSQL statement as it is", () => {
    // Act
    const sql = runnable("SELECT COUNT ( * ) FROM t", "postgres");

    // Assert
    expect(sql).toBe("SELECT COUNT ( * ) FROM t");
  });
});

describe("explainable with SQL Server statements", () => {
  const parameterized = "(@1 decimal(10,2))SELECT [id] FROM [t] WHERE [total]=@1";

  it("asks for values where the statement has parameters", () => {
    // Act
    const kind = explainable(parameterized, "sqlserver");

    // Assert
    expect(kind).toBe("needsValues");
  });

  it("takes a statement without parameters as it is", () => {
    // Act
    const kind = explainable("SELECT @@VERSION", "sqlserver");

    // Assert
    expect(kind).toBe("ready");
  });

  it("leaves out the parameter declarations", () => {
    // Act
    const text = runnable(parameterized, "sqlserver");

    // Assert
    expect(text).toBe("SELECT [id] FROM [t] WHERE [total]=@1");
  });
});

describe("explainable with Oracle statements", () => {
  it("asks for values where the statement has bind variables", () => {
    // Act
    const kind = explainable("SELECT * FROM orders WHERE id = :1", "oracle");

    // Assert
    expect(kind).toBe("needsValues");
  });

  it("takes a colon inside a string as it is", () => {
    // Act
    const kind = explainable("SELECT * FROM orders WHERE at = '10:30'", "oracle");

    // Assert
    expect(kind).toBe("ready");
  });
});
