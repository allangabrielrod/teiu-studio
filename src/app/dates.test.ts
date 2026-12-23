import { describe, expect, it } from "vitest";
import { clockTime, shortDate } from "./dates";

const now = new Date(2026, 11, 23, 12, 0);

describe("dates", () => {
  it("writes the time on a 24-hour clock", () => {
    // Act
    const time = clockTime(new Date(2026, 11, 23, 13, 5), "en-US");

    // Assert
    expect(time).toBe("13:05");
  });

  it("leaves the current year out of a date", () => {
    // Act
    const date = shortDate(new Date(2026, 11, 22), "en-US", now);

    // Assert
    expect(date).toBe("Dec 22");
  });

  it("writes the year of a date from another year", () => {
    // Act
    const date = shortDate(new Date(2025, 11, 22), "en-US", now);

    // Assert
    expect(date).toBe("Dec 22, 2025");
  });
});
