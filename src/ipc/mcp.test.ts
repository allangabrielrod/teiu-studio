import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { mcp, type McpApproval } from ".";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), Channel: class {} }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

const waiting = { id: "a", statement: "DELETE FROM t" } as McpApproval;
const unlisten = vi.fn();

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (command) => (command === "mcp_pending_approvals" ? [waiting] : undefined));
  vi.mocked(listen).mockReset();
  vi.mocked(listen).mockResolvedValue(unlisten);
  unlisten.mockReset();
});

describe("approvals", () => {
  it("says it is ready only once it listens", async () => {
    // Arrange
    const order: string[] = [];
    vi.mocked(listen).mockImplementation(async (event) => {
      order.push(String(event));
      return unlisten;
    });
    vi.mocked(invoke).mockImplementation(async (command) => {
      order.push(command);
      return [];
    });

    // Act
    await mcp.listenForApprovals(vi.fn(), vi.fn());

    // Assert
    expect(order).toEqual(["mcp://approval", "mcp://approval-closed", "mcp_approvals_ready", "mcp_pending_approvals"]);
  });

  it("shows the requests that were already waiting", async () => {
    // Arrange
    const show = vi.fn();

    // Act
    await mcp.listenForApprovals(show, vi.fn());

    // Assert
    expect(show).toHaveBeenCalledWith(waiting);
  });

  it("says it is no longer ready when it cannot start", async () => {
    // Arrange
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "mcp_pending_approvals") throw new Error("broken");
    });

    // Act
    await mcp.listenForApprovals(vi.fn(), vi.fn()).catch(() => {});

    // Assert
    expect(invoke).toHaveBeenLastCalledWith("mcp_approvals_ready", { ready: false });
  });

  it("says it is no longer ready when it stops", async () => {
    // Arrange
    const stop = await mcp.listenForApprovals(vi.fn(), vi.fn());

    // Act
    await stop();

    // Assert
    expect(invoke).toHaveBeenLastCalledWith("mcp_approvals_ready", { ready: false });
  });

  it("sends the answer for the request it was given for", async () => {
    // Act
    await mcp.answerApproval("a", false);

    // Assert
    expect(invoke).toHaveBeenCalledWith("mcp_answer_approval", { id: "a", allow: false });
  });
});
