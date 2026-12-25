import { describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { startingWith } = await import("./request");

describe("startingWith", () => {
  it("reads glob characters of a prefix literally", () => {
    // Act
    const pattern = startingWith("a*[1]?:");

    // Assert
    expect(pattern).toBe("a\\*\\[1\\]\\?:*");
  });
});
