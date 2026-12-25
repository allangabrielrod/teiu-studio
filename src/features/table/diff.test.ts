import { describe, expect, it } from "vitest";
import type { Cell, TableData } from "../../ipc";
import { addRow, rowsOf, setAddedValue, setValue, toggleDelete, noChanges, type Pending } from "./changes";
import { diffRows, type FileDiff } from "./diff";

const table = (types: string[], row: Cell[], clipped: [number, number][] = []): TableData => ({
  columns: ["id", "note", "doc"].slice(0, row.length).map((name, i) => ({ name, dataType: types[i], nullable: true, generated: false })),
  primaryKey: ["id"],
  rows: [row],
  clipped,
  truncated: false,
});

const edit = (data: TableData, column: string, value: Cell) => setValue(noChanges, rowsOf(data)[0], column, value);

/** The changed lines of a file, signed as on screen. */
const changedLines = (file: FileDiff) =>
  file.pairs
    .filter((pair) => pair.changed)
    .flatMap((pair) => [...(pair.old ? [`-${pair.old.text}`] : []), ...(pair.new ? [`+${pair.new.text}`] : [])]);

describe("diffRows", () => {
  const data = table(["integer", "text"], ["1", "paid"]);

  it("removes and adds only the line of the edited column", () => {
    // Act
    const [file] = diffRows(data, edit(data, "note", "shipped"));

    // Assert
    expect(changedLines(file)).toEqual(["-note: 'paid'", "+note: 'shipped'"]);
  });

  it("marks what differs inside a replaced line", () => {
    // Act
    const [file] = diffRows(data, edit(data, "note", "pain"));

    // Assert
    expect(file.pairs[1].new?.parts).toEqual(["note: 'pai", "n", "'"]);
  });

  it("names the row by its key", () => {
    // Act
    const [file] = diffRows(data, edit(data, "note", "shipped"));

    // Assert
    expect(file.key).toBe("id 1");
  });

  it("tells NULL from the text NULL", () => {
    // Act
    const [file] = diffRows(table(["integer", "text"], ["1", null]), edit(table(["integer", "text"], ["1", null]), "note", "NULL"));

    // Assert
    expect(changedLines(file)).toEqual(["-note: NULL", "+note: 'NULL'"]);
  });

  it("shows every column of a deleted row as removed", () => {
    // Act
    const [file] = diffRows(data, toggleDelete(noChanges, rowsOf(data)[0]));

    // Assert
    expect([file.kind, file.plus, changedLines(file)]).toEqual(["deleted", 0, ["-id: 1", "-note: 'paid'"]]);
  });

  it("shows the typed columns of a new row as added", () => {
    // Arrange
    const pending = setAddedValue(addRow(noChanges, 1), 1, "note", "new");

    // Act
    const [file] = diffRows(data, pending);

    // Assert
    expect([file.kind, file.key, changedLines(file)]).toEqual(["added", "", ["+note: 'new'"]]);
  });

  it("keeps a new row that takes every default", () => {
    // Act
    const files = diffRows(data, addRow(noChanges, 1));

    // Assert
    expect(files.map((file) => file.kind)).toEqual(["added"]);
  });

  it("keeps a changed row that the filter no longer loads", () => {
    // Arrange
    const pending = edit(data, "note", "shipped");

    // Act
    const files = diffRows({ ...data, rows: [] }, pending);

    // Assert
    expect(files.map(changedLines)).toEqual([["-note: 'paid'", "+note: 'shipped'"]]);
  });

  it("diffs a JSON value line by line, keeping every digit", () => {
    // Arrange
    const json = table(["integer", "text", "jsonb"], ["1", "a", '{"n":12345678901234567890,"tag":"a"}']);

    // Act
    const [file] = diffRows(json, edit(json, "doc", '{"n":12345678901234567890,"tag":"b"}'));

    // Assert
    expect(changedLines(file)).toEqual(['-    "tag": "a"', '+    "tag": "b"']);
  });

  it("shows a change of spacing alone in a JSON value", () => {
    // Arrange
    const json = table(["integer", "text", "json"], ["1", "a", '{"a":1}']);

    // Act
    const [file] = diffRows(json, edit(json, "doc", '{"a": 1}'));

    // Assert
    expect(changedLines(file)).toEqual([`-doc: '{"a":1}'`, `+doc: '{"a": 1}'`]);
  });

  it("writes out a carriage return, which would not be seen", () => {
    // Act
    const [file] = diffRows(data, edit(data, "note", "paid\r"));

    // Assert
    expect(changedLines(file)).toEqual(["-note: 'paid'", "+note: 'paid⟨U+000D⟩'"]);
  });

  it("flags a value that arrived cut", () => {
    // Arrange
    const cut = table(["integer", "text"], ["1", "long…"], [[0, 1]]);
    const pending: Pending = toggleDelete(noChanges, rowsOf(cut)[0]);

    // Act
    const [file] = diffRows(cut, pending);

    // Assert
    expect(file.pairs.map((pair) => !!pair.old?.cut)).toEqual([false, true]);
  });

  it("shows binary values without quotes", () => {
    // Arrange
    const binary = table(["integer", "varbinary(16)"], ["1", "0x0A1B"]);

    // Act
    const [file] = diffRows(binary, edit(binary, "note", "0xFF"));

    // Assert
    expect(changedLines(file)).toEqual(["-note: 0x0A1B", "+note: 0xFF"]);
  });
});
