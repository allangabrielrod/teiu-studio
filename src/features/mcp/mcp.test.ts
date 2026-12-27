import { describe, expect, it, vi } from "vitest";
import type { McpGrant, McpToolInfo } from "../../ipc";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { accessOf, needsConfirmation, noGrant, offers, standing } = await import("./mcp");

const read: McpToolInfo = { tool: "run_read", changesData: false, available: true, engines: ["postgres"] };
const write: McpToolInfo = { tool: "run_write", changesData: true, available: true, engines: ["postgres"] };
const writes: McpGrant = { ...noGrant, tools: { run_write: "allow" } };

const confirmed: McpGrant = { ...writes, productionWrites: true };
const asks: McpGrant = { ...confirmed, tools: { run_write: "ask" } };

describe("the access shown for a tool", () => {
  it("is Allow when a tool that changes data was allowed", () => {
    // Act
    const access = accessOf(writes, write, "postgres", "development");

    // Assert
    expect(access).toBe("allow");
  });

  it("is Off on production for a tool that changes data before it is confirmed", () => {
    // Act
    const access = accessOf(writes, write, "postgres", "production");

    // Assert
    expect(access).toBe("off");
  });

  it("is Allow on production once confirmed", () => {
    // Act
    const access = accessOf(confirmed, write, "postgres", "production");

    // Assert
    expect(access).toBe("allow");
  });
});

describe("the levels offered for a tool", () => {
  it("include Allow for a tool that changes data", () => {
    // Act
    const offered = offers("allow", write, "postgres");

    // Assert
    expect(offered).toBe(true);
  });

  it("leave out Allow for a tool that is not available yet", () => {
    // Act
    const offered = offers("allow", { ...read, available: false }, "postgres");

    // Assert
    expect(offered).toBe(false);
  });

  it("leave out Allow for a tool the engine does not have", () => {
    // Act
    const offered = offers("allow", read, "redis");

    // Assert
    expect(offered).toBe(false);
  });
});

describe("what production takes a confirmation for", () => {
  it("is writing for the first time", () => {
    // Act
    const needed = needsConfirmation(noGrant, { ...noGrant, tools: { run_write: "ask" } }, [write], "production");

    // Assert
    expect(needed).toBe(true);
  });

  it("is writing without asking", () => {
    // Act
    const needed = needsConfirmation(asks, confirmed, [write], "production");

    // Assert
    expect(needed).toBe(true);
  });

  it("is removing without asking", () => {
    // Arrange
    const after: McpGrant = { ...asks, limits: { ...asks.limits, destructive: "allow" } };

    // Act
    const needed = needsConfirmation(asks, after, [write], "production");

    // Assert
    expect(needed).toBe(true);
  });

  it("is not lowering a level", () => {
    // Act
    const needed = needsConfirmation(confirmed, asks, [write], "production");

    // Assert
    expect(needed).toBe(false);
  });

  it("is nothing outside production", () => {
    // Act
    const needed = needsConfirmation(noGrant, writes, [write], "development");

    // Assert
    expect(needed).toBe(false);
  });

  it("does not carry over what was allowed before the connection was on production", () => {
    // Act
    const grant = standing(writes, [write], "production");

    // Assert
    expect(grant.tools.run_write).toBe("off");
  });
});
