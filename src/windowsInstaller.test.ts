// The Windows installer cannot run in the tests, so these hold the parts of
// src-tauri/windows together: what a change elsewhere would silently break.
// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (path: string): string => readFileSync(`src-tauri/${path}`, "utf8");
const json = (path: string) => JSON.parse(read(path));

const nsis = json("tauri.windows.conf.json").bundle.windows.nsis;
const installer = [
  "windows/installer.nsi",
  "windows/integration.nsh",
  "windows/pages.nsh",
].map(read);

describe("Windows installer", () => {
  it("has a template copied from the installed Tauri CLI", () => {
    // Arrange
    const lock = JSON.parse(readFileSync("package-lock.json", "utf8"));
    const installed = lock.packages["node_modules/@tauri-apps/cli"].version;

    // Act
    const copied = installer[0].match(/from tauri-cli (\S+)/)?.[1];

    // Assert
    expect(copied).toBe(installed);
  });

  it("has every added text in each of its languages", () => {
    // Arrange
    const used = new Set(installer.join().match(/\$\(teiu\w+\)/g));
    const strings = read("windows/strings.nsh");

    // Act
    const missing = nsis.languages.flatMap((language: string) =>
      [...used]
        .map((use) => `LangString ${use.slice(2, -1)} \${LANG_${language.toUpperCase()}} "`)
        .filter((line) => !strings.includes(line)),
    );

    // Assert
    expect(missing).toEqual([]);
  });

  it("registers every file type the app declares", () => {
    // Act
    const declared = json("tauri.conf.json").bundle.fileAssociations.flatMap(
      (association: { ext: string[] }) => association.ext,
    );

    // Assert
    expect(declared).toEqual(["sql"]);
  });

  it("never deletes a folder with what is in it", () => {
    // Act
    const recursive = installer.join().match(/^\s*RMDir\s+\/r\b.*$/gim);

    // Assert
    expect(recursive).toBeNull();
  });

  it.each([
    ["sidebarImage", 164, 314],
    ["headerImage", 150, 57],
  ])("has a %s of the size NSIS expects", (name, width, height) => {
    // Arrange
    const bitmap = readFileSync(`src-tauri/${nsis[name]}`);

    // Act
    const size = [bitmap.readInt32LE(18), bitmap.readInt32LE(22)];

    // Assert
    expect(size).toEqual([width, height]);
  });
});
