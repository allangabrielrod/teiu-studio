import { describe, expect, it } from "vitest";
import { themeCss, themes } from ".";

describe("themeCss", () => {
  const rules = themeCss().split("\n");
  it("has one complete rule per theme", () => {
    expect(rules).toHaveLength(themes.length);
    for (const rule of rules) expect(rule).not.toContain("undefined");
  });
  it("sets the color scheme from the background", () => {
    expect(rules.find((r) => r.startsWith(".t-teiu{"))).toContain("color-scheme:dark");
    expect(rules.find((r) => r.startsWith(".t-teiu-light{"))).toContain("color-scheme:light");
  });
});
