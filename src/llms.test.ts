// site/llms.txt repeats what the page says, for readers that run no scripts.
// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (path: string): string => readFileSync(path, "utf8");
const llms = read("site/llms.txt");
const page = read("site/index.html");

describe("llms.txt", () => {
  it("names the databases that the page names", () => {
    // Arrange
    const onPage = page.match(/query and manage (.+?)\."/)?.[1];

    // Act
    const listed = llms.match(/^- Databases: (.+?)\./m)?.[1];

    // Assert
    expect(listed).toBe(onPage);
  });

  it("gives the install commands that the page gives", () => {
    // Arrange
    const onPage = new Set([...page.matchAll(/<code data-no-i18n="1">(.+?)<\/code>/g)].map((m) => m[1]));

    // Act
    const given = new Set([...llms.matchAll(/```\w+\n(.+?)\n```/g)].map((m) => m[1]));

    // Assert
    expect(given).toEqual(onPage);
  });

  it("is published with the site", () => {
    // Act
    const build = read("site/build.sh");

    // Assert
    expect(build).toContain('"$site/llms.txt"');
  });
});
