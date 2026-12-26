import { describe, expect, it } from "vitest";
import { columnWidths } from "./widths";

describe("column widths in another font", () => {
  it("grow with a wider character", () => {
    // Act
    const [width] = columnWidths(["name"], [["x".repeat(20)]], 10);

    // Assert
    expect(width).toBe(232);
  });
});
