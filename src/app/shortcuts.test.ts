import { describe, expect, it } from "vitest";
import { keyLabel, opensNewTab, opensSettings, savesQuery } from "./shortcuts";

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

describe("opensNewTab", () => {
  const t = { ...comma, key: "t" };

  it("accepts the command key and T on macOS", () => {
    // Act
    const opens = opensNewTab({ ...t, metaKey: true }, true);

    // Assert
    expect(opens).toBe(true);
  });

  it("accepts Ctrl and T elsewhere", () => {
    // Act
    const opens = opensNewTab({ ...t, ctrlKey: true }, false);

    // Assert
    expect(opens).toBe(true);
  });

  it("ignores Ctrl and T on macOS", () => {
    // Act
    const opens = opensNewTab({ ...t, ctrlKey: true }, true);

    // Assert
    expect(opens).toBe(false);
  });
});

describe("savesQuery", () => {
  const s = { key: "s", metaKey: false, ctrlKey: false, shiftKey: false, altKey: false };

  it("accepts the command key and S on macOS", () => {
    // Act
    const saves = savesQuery({ ...s, metaKey: true }, true);

    // Assert
    expect(saves).toBe(true);
  });

  it("accepts Ctrl and S elsewhere", () => {
    // Act
    const saves = savesQuery({ ...s, ctrlKey: true }, false);

    // Assert
    expect(saves).toBe(true);
  });

  it("ignores an S typed on its own", () => {
    // Act
    const saves = savesQuery(s, false);

    // Assert
    expect(saves).toBe(false);
  });
});
