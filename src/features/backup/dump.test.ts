import { describe, expect, it } from "vitest";
import { dumpFileName, selection, tableKey } from "./dump";

const tables = [
  { schema: "public", name: "customers", rows: 4 },
  { schema: "public", name: "orders", rows: null },
];

describe("selection", () => {
  it("checks every table when none was picked alone", () => {
    // Act
    const rows = selection(tables, {}, null);

    // Assert
    expect(rows.every((r) => r.structure && r.data)).toBe(true);
  });

  it("checks only the table picked in the object tree", () => {
    // Act
    const rows = selection(tables, {}, tables[1]);

    // Assert
    expect(rows.map((r) => r.data)).toEqual([false, true]);
  });

  it("keeps a box unchecked by hand", () => {
    // Arrange
    const choices = { [tableKey(tables[0])]: { data: false } };

    // Act
    const rows = selection(tables, choices, null);

    // Assert
    expect([rows[0].structure, rows[0].data]).toEqual([true, false]);
  });
});

describe("dumpFileName", () => {
  it("names the file after the database and the day", () => {
    // Act
    const name = dumpFileName("shop", false, new Date(2026, 0, 5));

    // Assert
    expect(name).toBe("shop_2026-01-05.sql");
  });

  it("ends a compressed file in .gz", () => {
    // Act
    const name = dumpFileName("shop", true, new Date(2026, 0, 5));

    // Assert
    expect(name).toBe("shop_2026-01-05.sql.gz");
  });
});
