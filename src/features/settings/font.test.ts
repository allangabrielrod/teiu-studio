import { describe, expect, it } from "vitest";
import tauri from "../../../src-tauri/tauri.conf.json";
import { bundledFonts, codeVariables, fontStack } from "./font";
import { defaults } from "./preferences";

const licenses = import.meta.glob<string>("../../../src-tauri/licenses/*.txt", { eager: true, query: "?raw", import: "default" });

describe("the editor font", () => {
  it("falls back to Fira Code", () => {
    // Act
    const stack = fontStack({ ...defaults, fontFamily: "Menlo" });

    // Assert
    expect(stack).toBe("'Menlo', 'Fira Code', ui-monospace, monospace");
  });

  it("cannot break out of the style with a typed name", () => {
    // Act
    const stack = fontStack({ ...defaults, fontFamily: "custom", customFont: "x'; color: red" });

    // Assert
    expect(stack).toBe("'x color red', 'Fira Code', ui-monospace, monospace");
  });

  it("thickens Extra bold with an outline where the font stops at Bold", () => {
    // Act
    const variables = codeVariables({ ...defaults, fontWeight: 800 });

    // Assert
    expect(variables["--code-stroke"]).toBe("0.35px");
  });

  it("leaves result grids in Fira Code when not asked to follow", () => {
    // Act
    const variables = codeVariables({ ...defaults, fontFamily: "Menlo", fontInGrids: false });

    // Assert
    expect(variables["--grid-font"]).toBe("'Fira Code', monospace");
  });

  it.each(bundledFonts)("ships the license of %s with the installers", (font) => {
    // Act
    const text = licenses[`../../../src-tauri/licenses/${font.toLowerCase().replace(/ /g, "-")}-OFL.txt`];

    // Assert
    expect(text).toContain("SIL OPEN FONT LICENSE");
  });

  it("bundles the license folder", () => {
    // Assert
    expect(tauri.bundle.resources).toHaveProperty(["licenses/"]);
  });
});
