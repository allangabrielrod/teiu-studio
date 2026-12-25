import { describe, expect, it, vi } from "vitest";
import type { McpGrant, McpToolInfo } from "../../ipc";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { accessOf, noGrant, offers } = await import("./mcp");

const read: McpToolInfo = { tool: "run_read", changesData: false, available: true, engines: ["postgres"] };
const write: McpToolInfo = { tool: "run_write", changesData: true, available: true, engines: ["postgres"] };
const writes: McpGrant = { ...noGrant, tools: { run_write: "allow" } };

describe("the access shown for a tool", () => {
  it("is never above Ask for a tool that changes data", () => {
    // Act
    const access = accessOf(writes, write, "postgres", "development");

    // Assert
    expect(access).toBe("ask");
  });

  it("is Off on production for a tool that changes data", () => {
    // Act
    const access = accessOf(writes, write, "postgres", "production");

    // Assert
    expect(access).toBe("off");
  });
});

describe("the levels offered for a tool", () => {
  it("leave out Allow for a tool that changes data", () => {
    // Act
    const offered = offers("allow", write, "postgres", "development");

    // Assert
    expect(offered).toBe(false);
  });

  it("leave out Ask on production for a tool that changes data", () => {
    // Act
    const offered = offers("ask", write, "postgres", "production");

    // Assert
    expect(offered).toBe(false);
  });

  it("include Allow on production for a tool that only reads", () => {
    // Act
    const offered = offers("allow", read, "postgres", "production");

    // Assert
    expect(offered).toBe(true);
  });

  it("leave out Allow for a tool that is not available yet", () => {
    // Act
    const offered = offers("allow", { ...read, available: false }, "postgres", "development");

    // Assert
    expect(offered).toBe(false);
  });

  it("leave out Allow for a tool the engine does not have", () => {
    // Act
    const offered = offers("allow", read, "redis", "development");

    // Assert
    expect(offered).toBe(false);
  });
});
