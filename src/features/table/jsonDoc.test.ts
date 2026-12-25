import { describe, expect, it } from "vitest";
import * as doc from "./jsonDoc";

const precise = '{"big":12345678901234567890,"money":0.1000000000000000055511151231257827,"scale":1.50,"exp":1E+400,"neg":-0}';

const root = (text: string) => doc.parseJson(text);

describe("JSON document", () => {
  it("writes every number as it was read", () => {
    // Act
    const written = doc.writeJson(root(precise));

    // Assert
    expect(written).toBe(precise);
  });

  it("keeps the other numbers when one value is edited", () => {
    // Act
    const edited = doc.setNode(root(precise), [2], doc.typedValue("2"));

    // Assert
    expect(doc.writeJson(edited)).toBe(precise.replace("1.50", "2"));
  });

  it("keeps a large number typed as a value", () => {
    // Act
    const typed = doc.typedValue("9007199254740993");

    // Assert
    expect(doc.writeJson(typed)).toBe("9007199254740993");
  });

  it("keeps the order of the keys, numeric ones included", () => {
    // Act
    const written = doc.writeJson(root('{"b":1,"10":2,"2":3}'));

    // Assert
    expect(written).toBe('{"b":1,"10":2,"2":3}');
  });

  it("keeps repeated keys", () => {
    // Act
    const written = doc.writeJson(root('{"a":1,"a":2}'));

    // Assert
    expect(written).toBe('{"a":1,"a":2}');
  });

  it("indents without rewriting tokens", () => {
    // Act
    const written = doc.writeJson(root('{"a":[1.0,{}],"b":"x, y: {}\\u00e9"}'), true);

    // Assert
    expect(written).toBe('{\n  "a": [\n    1.0,\n    {}\n  ],\n  "b": "x, y: {}\\u00e9"\n}');
  });

  it("takes a text that is not JSON as a string", () => {
    // Act
    const typed = doc.typedValue("new york");

    // Assert
    expect(typed).toEqual({ type: "scalar", raw: '"new york"' });
  });

  it("adds a key the object does not have", () => {
    // Act
    const added = doc.addChild(root('{"new_key":1}'), []);

    // Assert
    expect(doc.writeJson(added.root)).toBe('{"new_key":1,"new_key_2":null}');
  });

  it("removes an item of an array", () => {
    // Act
    const removed = doc.removeNode(root('{"a":[1,2,3]}'), [0, 1]);

    // Assert
    expect(doc.writeJson(removed)).toBe('{"a":[1,3]}');
  });

  it("renames a key where it is", () => {
    // Act
    const renamed = doc.renameKey(root('{"a":1,"b":2}'), [0], "c");

    // Assert
    expect(doc.writeJson(renamed as doc.JsonNode)).toBe('{"c":1,"b":2}');
  });

  it("refuses a key name the object already has", () => {
    // Act
    const renamed = doc.renameKey(root('{"a":1,"b":2}'), [0], "b");

    // Assert
    expect(renamed).toBe("taken");
  });
});

describe("saved JSON", () => {
  it("keeps the loaded text when the document says the same", () => {
    // Act
    const saved = doc.savedJson('{\n  "a": 1\n}', '{"a": 1}');

    // Assert
    expect(saved).toBe('{"a": 1}');
  });

  it("counts a number written another way as a change", () => {
    // Act
    const saved = doc.savedJson('{"a":1.5}', '{"a": 1.50}');

    // Assert
    expect(saved).toBe('{"a":1.5}');
  });
});

describe("SQL path", () => {
  const value = root('{"shipping":{"city":"x"},"items":[{"o\'k":1}]}');

  it("reads a text value with PostgreSQL's operators", () => {
    // Act
    const path = doc.sqlPath("postgres", "metadata", value, [1, 0, 0]);

    // Assert
    expect(path).toBe("metadata->'items'->0->>'o''k'");
  });

  it("writes a JSON path for MySQL", () => {
    // Act
    const path = doc.sqlPath("mysql", "Meta", value, [0]);

    // Assert
    expect(path).toBe("`Meta`->'$.shipping'");
  });
});
