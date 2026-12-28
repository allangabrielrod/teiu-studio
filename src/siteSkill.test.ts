// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (path: string): string => readFileSync(path, "utf8");
const page = read("site/index.html");
const script = read("site/app.js");
const readme = read("README.md");

const command = /npx skills add [^<\n'`]+/;

describe("the skill command on the website", () => {
  it("is the one in the README", () => {
    // Act
    const shown = page.match(command)?.[0];

    // Assert
    expect(shown).toBe(readme.match(command)?.[0]);
  });

  it("is what the Copy button copies", () => {
    // Act
    const copied = script.match(command)?.[0];

    // Assert
    expect(copied).toBe(page.match(command)?.[0]);
  });
});
