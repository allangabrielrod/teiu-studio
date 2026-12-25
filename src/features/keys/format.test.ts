import { describe, expect, it } from "vitest";
import { engineOf, worksWith } from "../../app/engines";
import { timeLeft, valueText } from "./format";

describe("timeLeft", () => {
  it("gives minutes for less than an hour", () => {
    // Act
    const text = timeLeft(29 * 60 + 40);

    // Assert
    expect(text).toBe("29 min");
  });

  it("gives nothing for a key that does not expire", () => {
    // Act
    const text = timeLeft(null);

    // Assert
    expect(text).toBeNull();
  });
});

describe("valueText", () => {
  it("lines up the fields of a hash", () => {
    // Act
    const text = valueText({ type: "hash", fields: [["user_id", "1001"], ["role", "admin"]] });

    // Assert
    expect(text).toBe("user_id   1001\nrole      admin");
  });

  it("numbers the items of a list", () => {
    // Act
    const text = valueText({ type: "list", items: ["a", "b"] });

    // Assert
    expect(text).toBe("1) a\n2) b");
  });
});

describe("worksWith", () => {
  it("offers import and export of the keys of a key-value engine", () => {
    // Act
    const offered = worksWith(engineOf({ engine: "redis" }), "transfer");

    // Assert
    expect(offered).toBe(true);
  });
});
