// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { languages } from "./i18n";

const script: string = readFileSync("site/app.js", "utf8");

describe("the website", () => {
  it("has every text in every language of the app", () => {
    // Arrange
    const texts: Record<string, string[]> = JSON.parse(script.match(/^const T = (\{.*\});$/m)![1]);

    // Act
    const short = Object.keys(texts).filter((key) => texts[key].length !== languages.length);

    // Assert
    expect(short).toEqual([]);
  });

  it("centres its full-width blocks right to left too", () => {
    // Arrange
    const styles: string = readFileSync("site/style.css", "utf8");

    // Act
    const leftOnly = styles.match(/margin-left:calc\(50% - 50vw\)/g);

    // Assert
    expect(leftOnly).toBeNull();
  });
});
