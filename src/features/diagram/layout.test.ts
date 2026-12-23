import { describe, expect, it } from "vitest";
import type { DiagramRelation, DiagramTable } from "../../ipc";
import { arrange, boxes, boxHeight, detail, extent, fit, routes } from "./layout";

const column = (name: string, primary = false, foreign = false) => ({ name, dataType: "bigint", primary, foreign });
const table = (name: string, ...columns: string[]): DiagramTable => ({ name, columns: (columns.length ? columns : ["id"]).map((c) => column(c)) });
const relation = (from: string, to: string): DiagramRelation => ({ table: from, columns: ["id"], target: to, targetColumns: ["id"] });

describe("detail", () => {
  it("writes the key marks before the type", () => {
    // Act
    const text = detail(column("id", true, true));

    // Assert
    expect(text).toBe("PK FK bigint");
  });
});

describe("fit", () => {
  it("cuts a text wider than its place", () => {
    // Act
    const text = fit("a_very_long_column_name", 40);

    // Assert
    expect(text).toBe("a_ve…");
  });
});

describe("arrange", () => {
  it("puts a referenced table to the left of the table that references it", () => {
    // Arrange
    const tables = [table("items"), table("orders")];

    // Act
    const positions = arrange(tables, [relation("items", "orders")]);

    // Assert
    expect(positions.orders.x).toBeLessThan(positions.items.x);
  });

  it("puts a table without foreign keys after the related ones", () => {
    // Arrange
    const tables = [table("alone"), table("items"), table("orders")];

    // Act
    const positions = arrange(tables, [relation("items", "orders")]);

    // Assert
    expect(positions.alone.x).toBeGreaterThan(positions.items.x);
  });

  it("places every table of a cycle of foreign keys", () => {
    // Arrange
    const tables = [table("a"), table("b")];

    // Act
    const positions = arrange(tables, [relation("a", "b"), relation("b", "a")]);

    // Assert
    expect(Object.keys(positions).sort()).toEqual(["a", "b"]);
  });

  it("does not overlap the boxes of a large schema", () => {
    // Arrange
    const tables = Array.from({ length: 60 }, (_, i) => table(`t${i}`, "a", "b", "c"));
    const relations = tables.slice(1).map((t) => relation(t.name, "t0"));

    // Act
    const all = boxes(tables, arrange(tables, relations));

    // Assert
    const overlaps = all.filter((a) =>
      all.some((b) => a !== b && a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height),
    );
    expect(overlaps).toEqual([]);
  });

  it("wraps a tall column of boxes into several", () => {
    // Arrange
    const tables = Array.from({ length: 60 }, (_, i) => table(`t${i}`, "a", "b", "c"));
    const relations = tables.slice(1).map((t) => relation(t.name, "t0"));

    // Act
    const positions = arrange(tables, relations);

    // Assert
    expect(Math.max(...tables.map((t) => positions[t.name].y + boxHeight(t)))).toBeLessThanOrEqual(1600);
  });
});

describe("routes", () => {
  const tables = [table("a", "x", "id"), table("b")];

  it("starts at the line of the foreign key column", () => {
    // Arrange
    const all = boxes(tables, { a: { x: 500, y: 0 }, b: { x: 0, y: 0 } });

    // Act
    const [line] = routes(all, [relation("a", "b")]);

    // Assert
    expect(line[0]).toEqual({ x: 500, y: 72.5 });
  });

  it("turns beside the referencing table when the target is far", () => {
    // Arrange
    const all = boxes(tables, { a: { x: 1000, y: 0 }, b: { x: 0, y: 0 } });

    // Act
    const [line] = routes(all, [relation("a", "b")]);

    // Assert
    expect(line[1].x).toBe(950);
  });

  it("goes around the side of a table that references itself", () => {
    // Arrange
    const all = boxes(tables, { a: { x: 0, y: 0 }, b: { x: 500, y: 0 } });

    // Act
    const [line] = routes(all, [relation("a", "a")]);

    // Assert
    expect(line[1].x).toBeGreaterThan(all[0].width);
  });

  it("draws nothing for a table that is not in the diagram", () => {
    // Act
    const lines = routes(boxes(tables, { a: { x: 0, y: 0 }, b: { x: 500, y: 0 } }), [relation("a", "gone")]);

    // Assert
    expect(lines).toEqual([]);
  });
});

describe("extent", () => {
  it("includes a line that goes past the last box", () => {
    // Act
    const size = extent([], [[{ x: 900, y: 0 }]]);

    // Assert
    expect(size.width).toBe(940);
  });
});
