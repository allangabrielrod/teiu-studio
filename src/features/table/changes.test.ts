import { describe, expect, it } from "vitest";
import type { TableData } from "../../ipc";
import { addRow, countChanges, noChanges, rowsOf, setAddedValue, setValue, toChanges, toggleDelete, visibleRows } from "./changes";

const data: TableData = {
  columns: ["id", "status"].map((name) => ({ name, dataType: "text", nullable: true, generated: false })),
  primaryKey: ["id"],
  rows: [["1", "paid"]],
  clipped: [],
  truncated: false,
};
const [row] = rowsOf(data);
const key = [{ column: "id", value: "1" }];

describe("rowsOf", () => {
  it("identifies a row by its primary key", () => {
    // Act
    const [first] = rowsOf(data);

    // Assert
    expect(first.key).toEqual(key);
  });

  it("gives no key to the rows of a table without a primary key", () => {
    // Act
    const [first] = rowsOf({ ...data, primaryKey: [] });

    // Assert
    expect(first.key).toBeNull();
  });

  it("gives no key to a row whose key arrived cut", () => {
    // Act
    const [first] = rowsOf({ ...data, clipped: [[0, 0]] });

    // Assert
    expect(first.key).toBeNull();
  });
});

describe("pending changes", () => {
  it("writes an edit as an update of the row's key", () => {
    // Act
    const changes = toChanges(setValue(noChanges, row, "status", "shipped"));

    // Assert
    expect(changes).toEqual([{ kind: "update", key, values: [{ column: "status", value: "shipped" }], old: [{ column: "status", value: "paid" }] }]);
  });

  it("drops an edit that puts the original value back", () => {
    // Arrange
    const edited = setValue(noChanges, row, "status", "shipped");

    // Act
    const pending = setValue(edited, row, "status", "paid");

    // Assert
    expect(countChanges(pending)).toBe(0);
  });

  it("keeps the key as read when the key itself is edited", () => {
    // Act
    const changes = toChanges(setValue(noChanges, row, "id", "2"));

    // Assert
    expect(changes).toMatchObject([{ key }]);
  });

  it("writes a deleted row as a delete, ignoring its edits", () => {
    // Arrange
    const edited = setValue(noChanges, row, "status", "shipped");

    // Act
    const changes = toChanges(toggleDelete(edited, row));

    // Assert
    expect(changes).toMatchObject([{ kind: "delete", key }]);
  });

  it("sends every loaded value of a deleted row, to detect changes by others", () => {
    // Act
    const changes = toChanges(toggleDelete(noChanges, row));

    // Assert
    expect(changes).toMatchObject([{ old: [{ column: "id", value: "1" }, { column: "status", value: "paid" }] }]);
  });

  it("does not compare a value that arrived cut", () => {
    // Arrange
    const [cut] = rowsOf({ ...data, clipped: [[0, 1]] });

    // Act
    const changes = toChanges(toggleDelete(noChanges, cut));

    // Assert
    expect(changes).toMatchObject([{ old: [{ column: "id", value: "1" }] }]);
  });

  it("inserts only the columns typed in a new row", () => {
    // Arrange
    const added = addRow(noChanges, 1);

    // Act
    const changes = toChanges(setAddedValue(added, 1, "status", null));

    // Assert
    expect(changes).toEqual([{ kind: "insert", values: [{ column: "status", value: null }] }]);
  });

  it("changes nothing on a row without a key", () => {
    // Arrange
    const [keyless] = rowsOf({ ...data, primaryKey: [] });

    // Act
    const pending = toggleDelete(noChanges, keyless);

    // Assert
    expect(pending).toBe(noChanges);
  });
});

describe("visibleRows", () => {
  it("keeps showing a changed row the filter no longer returns", () => {
    // Arrange
    const pending = setValue(noChanges, row, "status", "shipped");

    // Act
    const rows = visibleRows({ ...data, rows: [] }, pending);

    // Assert
    expect(rows.map((r) => r.key)).toEqual([key]);
  });
});
