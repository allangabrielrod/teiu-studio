import { describe, expect, it } from "vitest";
import { findText, noQuery, parseFind } from "./find";

describe("find text", () => {
  it("reads back the find it wrote", () => {
    // Arrange
    const query = { filter: '{"a": 1}', sort: '{"b": -1}', projection: '{"a": 1}' };

    // Act
    const read = parseFind(findText("shop", "a.b", query));

    // Assert
    expect(read).toEqual({ database: "shop", name: "a.b", query });
  });

  it("leaves out the parts that are empty", () => {
    // Act
    const text = findText("shop", "products", noQuery);

    // Assert
    expect(text).toBe("find shop.products");
  });

  it("does not take SQL for a find", () => {
    // Act
    const read = parseFind("SELECT 1");

    // Assert
    expect(read).toBeNull();
  });
});
