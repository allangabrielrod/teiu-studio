/// <reference types="vite/client" />
import { describe, expect, it } from "vitest";
import { version } from "../../package.json";

const files = import.meta.glob<string>(["/src-tauri/tauri.conf.json", "/src-tauri/Cargo.toml"], {
  query: "?raw",
  import: "default",
  eager: true,
});

describe("app version", () => {
  it("is the same in the bundle configuration as in package.json", () => {
    // Act
    const bundled = JSON.parse(files["/src-tauri/tauri.conf.json"]).version;

    // Assert
    expect(bundled).toBe(version);
  });

  it("is the same in the Rust package as in package.json", () => {
    // Act
    const crate = /^version = "(.+)"$/m.exec(files["/src-tauri/Cargo.toml"])?.[1];

    // Assert
    expect(crate).toBe(version);
  });
});
