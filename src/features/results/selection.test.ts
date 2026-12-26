import { describe, expect, it } from "vitest";
import { copyText, countCells, type Block } from "./selection";
import type { Cell } from "../../ipc";

const names = ["id", "note"];
const grid = (rows: Cell[][]) => (r: number, c: number) => rows[r][c];
const all = (rows: number, columns: number): Block[] => [{ a: [0, 0], b: [rows - 1, columns - 1] }];

describe("countCells", () => {
  it("counts a cell held by two blocks once", () => {
    // Arrange
    const blocks: Block[] = [{ a: [0, 0], b: [1, 0] }, { a: [1, 0], b: [1, 1] }];

    // Act
    const count = countCells(blocks);

    // Assert
    expect(count).toBe(3);
  });
});

describe("copyText", () => {
  it("separates columns with tabs and rows with newlines", () => {
    // Arrange
    const value = grid([["1", "a"], ["2", "b"]]);

    // Act
    const text = copyText("tsv", all(2, 2), names, value);

    // Assert
    expect(text).toBe("1\ta\n2\tb");
  });

  it("writes NULL as an empty field, apart from empty text and the text NULL", () => {
    // Arrange
    const value = grid([[null, ""], ["NULL", "x"]]);

    // Act
    const text = copyText("tsv", all(2, 2), names, value);

    // Assert
    expect(text).toBe('\t""\nNULL\tx');
  });

  it("quotes a value with tabs or newlines instead of changing it", () => {
    // Arrange
    const value = grid([["1", "a\tb\nc"]]);

    // Act
    const text = copyText("tsv", all(1, 2), names, value);

    // Assert
    expect(text).toBe('1\t"a\tb\nc"');
  });

  it("copies a single value as it is", () => {
    // Arrange
    const value = grid([['say "hi"\nthen go']]);

    // Act
    const text = copyText("tsv", all(1, 1), names, value);

    // Assert
    expect(text).toBe('say "hi"\nthen go');
  });

  it("puts the column names above the rows when asked for headers", () => {
    // Arrange
    const value = grid([["1", "a"]]);

    // Act
    const text = copyText("headers", all(1, 2), names, value);

    // Assert
    expect(text).toBe("id\tnote\n1\ta");
  });

  it("writes CSV with NULL empty and empty text quoted", () => {
    // Arrange
    const value = grid([[null, ""]]);

    // Act
    const text = copyText("csv", all(1, 2), names, value);

    // Assert
    expect(text).toBe('id,note\n,""');
  });

  it("keeps a spreadsheet from running a CSV value as a formula", () => {
    // Arrange
    const value = grid([["=1+1", "@cmd"]]);

    // Act
    const text = copyText("csv", all(1, 2), names, value);

    // Assert
    expect(text).toBe("id,note\n'=1+1,'@cmd");
  });

  it("leaves a negative number in CSV as it is", () => {
    // Arrange
    const value = grid([["-5.20"]]);

    // Act
    const text = copyText("csv", all(1, 1), names, value);

    // Assert
    expect(text).toBe("id\n-5.20");
  });

  it("tells NULL, empty text and the text NULL apart in JSON", () => {
    // Arrange
    const value = grid([[null, ""], ["NULL", "x"]]);

    // Act
    const text = copyText("json", all(2, 2), names, value);

    // Assert
    expect(JSON.parse(text)).toEqual([{ id: null, note: "" }, { id: "NULL", note: "x" }]);
  });

  it("numbers repeated column names in JSON", () => {
    // Arrange
    const value = grid([["1", "2"]]);

    // Act
    const text = copyText("json", all(1, 2), ["id", "id"], value);

    // Assert
    expect(JSON.parse(text)).toEqual([{ id: "1", id_2: "2" }]);
  });

  it("leaves a cell that is not selected out of the JSON object of its row", () => {
    // Arrange
    const blocks: Block[] = [{ a: [0, 0], b: [0, 0] }, { a: [1, 1], b: [1, 1] }];
    const value = grid([["1", "a"], ["2", "b"]]);

    // Act
    const text = copyText("json", blocks, names, value);

    // Assert
    expect(JSON.parse(text)).toEqual([{ id: "1" }, { note: "b" }]);
  });

  it("leaves a column left to the server's default out of the JSON object", () => {
    // Arrange
    const value = () => undefined;

    // Act
    const text = copyText("json", all(1, 2), names, value);

    // Assert
    expect(JSON.parse(text)).toEqual([{}]);
  });
});

describe("a selection of very many cells", () => {
  it("is counted without listing them", () => {
    // Arrange
    const blocks: Block[] = [{ a: [0, 0], b: [199_999, 199] }, { a: [199_999, 0], b: [200_000, 0] }];

    // Act
    const count = countCells(blocks);

    // Assert
    expect(count).toBe(40_000_001);
  });
});
