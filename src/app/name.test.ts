/// <reference types="vite/client" />
import { describe, expect, it } from "vitest";

const shown = import.meta.glob<string>(
  ["/src/**/*.{ts,tsx}", "/src/i18n/locales/*.json", "/src/i18n/app/*.json", "/index.html", "!/src/**/*.test.{ts,tsx}"],
  { query: "?raw", import: "default", eager: true },
);
const configured = import.meta.glob<string>(["/src-tauri/tauri.conf.json", "/src-tauri/tauri.macos.conf.json", "/src-tauri/Info.plist"], { query: "?raw", import: "default", eager: true });

/** Files that write the name in another way than "Teiú Studio". */
const misspelled = (files: Record<string, string>, name: RegExp) =>
  Object.entries(files).filter(([, text]) => name.test(text)).map(([file]) => file);

describe("app name", () => {
  it("is written Teiú Studio in the interface", () => {
    // Act
    const files = misspelled(shown, /teiu[ -]studio/i);

    // Assert
    expect(files).toEqual([]);
  });

  it("is written Teiú Studio in the window and system names", () => {
    // Act
    const files = misspelled(configured, /"teiu studio"|>teiu[ -]studio</i);

    // Assert
    expect(files).toEqual([]);
  });
});
