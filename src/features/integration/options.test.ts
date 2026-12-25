import { describe, expect, it } from "vitest";
import { choose, options } from "./options";

const none = { defaultApp: false, openWith: false, menu: false };

describe("choose", () => {
  it("lists the app in Open with when it becomes the default", () => {
    // Act
    const next = choose(none, "defaultApp", true);

    // Assert
    expect(next.openWith).toBe(true);
  });

  it("gives up the default when the app leaves Open with", () => {
    // Act
    const next = choose({ ...none, defaultApp: true, openWith: true }, "openWith", false);

    // Assert
    expect(next.defaultApp).toBe(false);
  });
});

describe("options", () => {
  it("leaves only the default app to choose for a package", () => {
    // Act
    const free = options("package").filter((o) => !o.fixed).map((o) => o.key);

    // Assert
    expect(free).toEqual(["defaultApp"]);
  });
});
