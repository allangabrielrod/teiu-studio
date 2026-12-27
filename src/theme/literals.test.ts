// Colors come from the theme's tokens, so that every theme can change them.
import { expect, it } from "vitest";

const sources = import.meta.glob<string>("../**/*.tsx", { query: "?raw", import: "default", eager: true });

it("has no color written in a component", () => {
  // Act
  const found = Object.entries(sources)
    .filter(([path]) => !path.includes(".test."))
    .flatMap(([path, text]) => [...text.matchAll(/["'`](#[0-9a-f]{3,8}|rgba?\([^"'`]*)["'`]/gi)].map((match) => `${path}: ${match[1]}`));

  // Assert
  expect(found).toEqual([]);
});
