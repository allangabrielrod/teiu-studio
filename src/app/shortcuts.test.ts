import { describe, expect, it } from "vitest";
import { keyLabel, opensSettings } from "./shortcuts";

const comma = { key: ",", metaKey: false, ctrlKey: false, shiftKey: false, altKey: false };

describe("keyLabel", () => {
  it("uses the command key on macOS", () => {
    // Act
    const label = keyLabel("K", true);

    // Assert
    expect(label).toBe("⌘ K");
  });

  it("uses Ctrl elsewhere", () => {
    // Act
    const label = keyLabel("K", false);

    // Assert
    expect(label).toBe("Ctrl K");
  });
});

describe("opensSettings", () => {
  it("accepts the command key and a comma on macOS", () => {
    // Act
    const opens = opensSettings({ ...comma, metaKey: true }, true);

    // Assert
    expect(opens).toBe(true);
  });

  it("accepts Ctrl and a comma elsewhere", () => {
    // Act
    const opens = opensSettings({ ...comma, ctrlKey: true }, false);

    // Assert
    expect(opens).toBe(true);
  });

  it("ignores a comma typed on its own", () => {
    // Act
    const opens = opensSettings(comma, false);

    // Assert
    expect(opens).toBe(false);
  });
});
