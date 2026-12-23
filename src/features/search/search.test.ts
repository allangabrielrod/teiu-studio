import { describe, expect, it } from "vitest";
import { search, type Result } from "./search";

const result = (label: string, kind = "Table"): Result => ({ key: label, label, kind, open: () => {} });
const labels = (found: Result[]) => found.map((r) => r.label);

describe("search", () => {
  it("finds a result by part of its name, ignoring case", () => {
    // Arrange
    const results = [result("Customers"), result("orders")];

    // Act
    const found = search(results, " TOM ");

    // Assert
    expect(labels(found)).toEqual(["Customers"]);
  });

  it("finds a result by its kind", () => {
    // Arrange
    const results = [result("orders"), result("shop", "Connection")];

    // Act
    const found = search(results, "connec");

    // Assert
    expect(labels(found)).toEqual(["shop"]);
  });

  it("returns at most nine results", () => {
    // Arrange
    const results = Array.from({ length: 12 }, (_, i) => result(`t${i}`));

    // Act
    const found = search(results, "");

    // Assert
    expect(found).toHaveLength(9);
  });
});
