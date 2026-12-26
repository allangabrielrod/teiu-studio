import { describe, expect, it } from "vitest";
// @ts-expect-error: a script of the release, without types.
import { manifest } from "../../scripts/latest-json.mjs";

/** A release with every file and its signature, but for `missing`. */
const build = (missing = "") =>
  manifest(
    (name: string) => (name === missing ? null : { size: 4, signature: `signature of ${name}\n` }),
    "1.2.3",
    "owner/repo",
    "Notes\n",
    "2026-12-26T00:00:00Z",
  );

describe("latest.json", () => {
  it("points each package type at its own file under its release name", () => {
    // Act
    const { platforms } = build();

    // Assert
    expect(platforms["linux-aarch64-deb"].url).toBe("https://github.com/owner/repo/releases/download/v1.2.3/teiu-studio_1.2.3_linux_arm64.deb");
  });

  it("covers both processors of the three systems", () => {
    // Act
    const targets = Object.keys(build().platforms);

    // Assert
    expect(targets).toHaveLength(18);
  });

  it("carries the signature and size of the file", () => {
    // Act
    const platform = build().platforms["darwin-x86_64"];

    // Assert
    expect([platform.signature, platform.size]).toEqual(["signature of teiu-studio_1.2.3_macos_x64.app.tar.gz", 4]);
  });

  it("is not written when a file is missing", () => {
    // Act
    const write = () => build("teiu-studio_1.2.3_windows_x64.exe");

    // Assert
    expect(write).toThrow("teiu-studio_1.2.3_windows_x64.exe or its signature is missing");
  });
});
