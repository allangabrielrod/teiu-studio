import { describe, expect, it } from "vitest";
import { command, fieldsOf, problem, toText, typed, type Draft } from "./edit";

const original = '{"_id": {"$oid": "65a0f1c2e4b0f1c2e4b0f1c2"}, "price": 12.0, "stock": 7}';
const draft = (change: Partial<Draft> = {}): Draft => ({ owner: "o", original, fields: fieldsOf(original), tab: "fields", text: "", bad: null, ...change });

describe("a document read into fields", () => {
  it("tells a double without decimals from an integer", () => {
    // Act
    const types = fieldsOf(original).map((f) => f.type);

    // Assert
    expect(types).toEqual(["oid", "double", "int"]);
  });

  it("writes a double back with its point", () => {
    // Act
    const text = toText(fieldsOf('{"a": 12.0}'));

    // Assert
    expect(text).toBe('{\n  "a": 12.0\n}');
  });

  it("keeps the order of fields named like numbers", () => {
    // Act
    const names = fieldsOf('{"b": 1, "2": 2}').map((f) => f.name);

    // Assert
    expect(names).toEqual(["b", "2"]);
  });

  it("keeps a type it has no control for as it was written", () => {
    // Act
    const text = toText(fieldsOf('{"big": {"$numberLong": "9007199254740993"}}'));

    // Assert
    expect(text).toBe('{\n  "big": { "$numberLong": "9007199254740993" }\n}');
  });
});

describe("saving a document", () => {
  it("runs nothing when nothing changed", () => {
    // Act
    const found = command(draft(), "products");

    // Assert
    expect(found).toBe("");
  });

  it("replaces the document found by its _id", () => {
    // Arrange
    const fields = fieldsOf(original).map((f) => (f.name === "stock" ? { ...f, value: "8" } : f));

    // Act
    const found = command(draft({ fields }), "products");

    // Assert
    expect(found).toBe('db.products.replaceOne({ _id: ObjectId("65a0f1c2e4b0f1c2e4b0f1c2") }, {\n  _id: ObjectId("65a0f1c2e4b0f1c2e4b0f1c2"),\n  price: Double(12),\n  stock: 8\n})');
  });

  it("refuses another _id typed as JSON", () => {
    // Act
    const edited = typed(draft(), '{"_id": 1}');

    // Assert
    expect(problem(edited)).toBe("_id cannot be changed.");
  });

  it("refuses a value that does not fit its type", () => {
    // Arrange
    const fields = fieldsOf(original).map((f) => (f.name === "stock" ? { ...f, value: "many" } : f));

    // Act
    const found = problem(draft({ fields }));

    // Assert
    expect(found).toBe("Int32 needs a whole number.");
  });
});
