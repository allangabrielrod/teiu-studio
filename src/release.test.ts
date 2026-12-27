// What builds, publishes and installs a release runs outside the app, so these hold it to
// what the app expects.
// @ts-expect-error type error without @types/node package
import { execFileSync } from "node:child_process";
// @ts-expect-error type error without @types/node package
import { chmodSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
// @ts-expect-error type error without @types/node package
import { tmpdir } from "node:os";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

const WORKFLOWS = ".github/workflows";
const workflows: string[] = readdirSync(WORKFLOWS);

describe.each(workflows)("the workflow %s", (file) => {
  it("pins every action to a commit", () => {
    // Arrange
    const used = [...readFileSync(`${WORKFLOWS}/${file}`, "utf8").matchAll(/uses: *(\S+)/g)].map((match) => match[1]);

    // Act
    const loose = used.filter((action) => !/@[0-9a-f]{40}$/.test(action));

    // Assert
    expect(loose).toEqual([]);
  });
});

it("publishes the site with the newest full release", () => {
  // Act
  const asked = readFileSync(`${WORKFLOWS}/site.yml`, "utf8").match(/gh api "([^"]+)"/)?.[1];

  // Assert
  expect(asked).toBe("repos/$GITHUB_REPOSITORY/releases/latest");
});

it("installs the newest full release on Windows", () => {
  // Act
  const asked = readFileSync("install.ps1", "utf8").match(/Invoke-RestMethod "([^"]+)"/)?.[1];

  // Assert
  expect(asked).toBe("https://api.github.com/repos/$repo/releases/latest");
});

describe("install.sh", () => {
  let folder: string;
  beforeEach(() => {
    folder = mkdtempSync(`${tmpdir()}/teiu-install-`);
  });
  afterEach(() => rmSync(folder, { recursive: true }));

  it("installs the newest full release", () => {
    // Arrange
    // It answers for that release only, and stops the script at its first download.
    const curl = `#!/bin/sh
for last; do :; done
case "$*" in
  *api.github.com/repos/*/releases/latest*) printf '{\\n  "tag_name": "v9.8.7"\\n}\\n' > "$last" ;;
  *) exit 1 ;;
esac
`;
    writeFileSync(`${folder}/curl`, curl);
    chmodSync(`${folder}/curl`, 0o755);

    // Act
    const output: string = execFileSync("sh", ["-c", `PATH="${folder}:$PATH" TEIU_INSTALL_DIR="${folder}" sh install.sh 2>&1 || true`], { encoding: "utf8" });

    // Assert
    expect(output).toContain("Downloading teiu-studio_9.8.7_");
  });
});
