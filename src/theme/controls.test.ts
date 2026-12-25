import { describe, expect, it } from "vitest";
// @ts-expect-error there is no @types/node, and Vitest empties stylesheet imports
import { readFileSync } from "node:fs";

const css: string = readFileSync("src/theme/app.css", "utf8");

describe("native controls", () => {
  it("takes the accent of the theme in checkboxes", () => {
    // Act
    const rule = css.match(/input\[type="checkbox"\][^{]*\{([^}]*)\}/)?.[1];

    // Assert
    expect(rule).toContain("accent-color: var(--accent)");
  });
});

describe("engine badges", () => {
  it("leaves the badge class to the design", () => {
    // Act
    const restyled = css.match(/^\.srv\b[^{]*\{/m);

    // Assert
    expect(restyled).toBeNull();
  });
});
