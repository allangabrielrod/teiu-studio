import { describe, expect, it } from "vitest";
import { commands, isScore, problem, rowsOf, type Draft, type Editable } from "./edit";

function draft(value: Editable, rows = rowsOf(value), ttl: number | null = null): Draft {
  return { owner: "r:0", details: { key: "k", kind: value.type, ttl, value, truncated: false, binary: false }, text: value.type === "string" ? value.value : "", rows };
}

const hash: Editable = { type: "hash", fields: [["a", "1"], ["b", "2"]] };
const list: Editable = { type: "list", items: ["x", "y"] };

describe("the commands an edit runs", () => {
  it("is empty for an untouched value", () => {
    // Act
    const lines = commands(draft(hash));

    // Assert
    expect(lines).toEqual([]);
  });

  it("writes only the changed fields and removes the dropped ones", () => {
    // Arrange
    const edited = draft(hash, [{ id: 0, a: "a", b: "new value" }]);

    // Act
    const lines = commands(edited);

    // Assert
    expect(lines).toEqual(['HSET k a "new value"', "HDEL k b"]);
  });

  it("writes a shorter list again, keeping its expiry", () => {
    // Arrange
    const edited = draft(list, [{ id: 1, a: "y", b: "" }], 60);

    // Act
    const lines = commands(edited);

    // Assert
    expect(lines).toEqual(["MULTI", "DEL k", "RPUSH k y", "PEXPIRE k <remaining>", "EXEC"]);
  });

  it("sets changed items of a list in place and appends the new ones", () => {
    // Arrange
    const edited = draft(list, [{ id: 0, a: "z", b: "" }, { id: 1, a: "y", b: "" }, { id: 2, a: "w", b: "" }]);

    // Act
    const lines = commands(edited);

    // Assert
    expect(lines).toEqual(["LSET k 0 z", "RPUSH k w"]);
  });
});

describe("what keeps an edit from being saved", () => {
  it("refuses a field written twice", () => {
    // Arrange
    const edited = draft(hash, [{ id: 0, a: "a", b: "1" }, { id: 1, a: "a", b: "2" }]);

    // Act
    const found = problem(edited);

    // Assert
    expect(found).toBe("Field names must be unique.");
  });

  it("accepts an empty field name the key already had", () => {
    // Act
    const found = problem(draft({ type: "hash", fields: [["", "1"]] }));

    // Assert
    expect(found).toBeNull();
  });

  it("refuses to leave a key without elements", () => {
    // Act
    const found = problem(draft(list, []));

    // Assert
    expect(found).toBe("A key cannot be empty. Use Delete instead.");
  });

  it("reads infinity as a score", () => {
    // Assert
    expect(isScore("-inf")).toBe(true);
  });
});
