// @ts-expect-error type error without @types/node package
import { execFileSync } from "node:child_process";
// @ts-expect-error type error without @types/node package
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
// @ts-expect-error type error without @types/node package
import { tmpdir } from "node:os";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

let out: string;
let page: string;

beforeAll(() => {
  out = mkdtempSync(`${tmpdir()}/teiu-site-`);
  execFileSync("sh", ["site/build.sh", "1.2.3", out]);
  page = readFileSync(`${out}/index.html`, "utf8");
});

afterAll(() => rmSync(out, { recursive: true, force: true }));

describe("the built website", () => {
  it.each(["app.js", "style.css"])("asks for %s at an address that follows its content", (file) => {
    // Act
    const asked = page.match(new RegExp(`"${file.replace(".", "\\.")}\\?v=(\\d+)"`))?.[1];

    // Assert
    const sum: string = execFileSync("cksum", [`${out}/${file}`], { encoding: "utf8" });
    expect(asked).toBe(sum.split(" ")[0]);
  });
});
