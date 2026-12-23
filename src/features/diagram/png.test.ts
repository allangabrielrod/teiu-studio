import { describe, expect, it, vi } from "vitest";
import { boxes } from "./layout";
import { paint, scale, tokens, type Colors } from "./png";

const colors = Object.fromEntries(tokens.map((name) => [name, `${name}-color`])) as Colors;
const tables = [{ name: "orders", columns: [{ name: "customer_id", dataType: "bigint", primary: false, foreign: true }] }];

/** A canvas context that remembers the text and the colors it was given. */
function recorder() {
  const texts: string[] = [];
  const used = new Set<string>();
  const ctx = new Proxy({} as Record<string, unknown>, {
    get: (target, key: string) => target[key] ?? (key === "fillText" ? (text: string) => texts.push(text) : vi.fn()),
    set: (target, key: string, value: string) => {
      if (key === "fillStyle" || key === "strokeStyle") used.add(value);
      target[key] = value;
      return true;
    },
  });
  return { ctx: ctx as unknown as CanvasRenderingContext2D, texts, used };
}

describe("paint", () => {
  const all = boxes(tables, { orders: { x: 0, y: 0 } });

  it("writes the table, its columns and their marks", () => {
    // Arrange
    const { ctx, texts } = recorder();

    // Act
    paint(ctx, all, [], colors);

    // Assert
    expect(texts).toEqual(["orders", "FK bigint", "customer_id"]);
  });

  it("uses only the colors of the theme", () => {
    // Arrange
    const { ctx, used } = recorder();

    // Act
    paint(ctx, all, [[{ x: 0, y: 0 }, { x: 10, y: 0 }]], colors);

    // Assert
    expect([...used].filter((color) => !color.endsWith("-color"))).toEqual([]);
  });
});

describe("scale", () => {
  it("doubles the pixels of a small diagram", () => {
    // Act
    const factor = scale(800, 600);

    // Assert
    expect(factor).toBe(2);
  });

  it("keeps a huge diagram within what a canvas holds", () => {
    // Act
    const factor = scale(40_000, 2_000);

    // Assert
    expect(40_000 * factor).toBeLessThanOrEqual(16_000);
  });
});
