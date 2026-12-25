import { describe, expect, it } from "vitest";
import { themeCss, themes } from ".";

describe("themeCss", () => {
  const rule = (id: string) => themeCss().split("\n").find((r) => r.startsWith(`.t-${id}{`));

  it("has one rule per theme", () => {
    // Act
    const rules = themeCss().split("\n");

    // Assert
    expect(rules).toHaveLength(themes.length);
  });

  it("gives every color of every rule a value", () => {
    // Act
    const css = themeCss();

    // Assert
    expect(css).not.toContain("undefined");
  });

  it("gives every theme the spacing scale", () => {
    // Act
    const rules = themeCss().split("\n");

    // Assert
    expect(rules.every((r) => r.includes("--space-12:12px"))).toBe(true);
  });

  it("sets a dark color scheme for a dark background", () => {
    // Act
    const dark = rule("teiu");

    // Assert
    expect(dark).toContain("color-scheme:dark");
  });

  it("sets a light color scheme for a light background", () => {
    // Act
    const light = rule("teiu-light");

    // Assert
    expect(light).toContain("color-scheme:light");
  });
});
