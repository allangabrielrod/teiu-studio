import { beforeEach, describe, expect, it, vi } from "vitest";

const handlers: Record<string, (event: { payload: unknown }) => void> = {};
const invoke = vi.fn(async (_command: string) => [] as unknown[]);
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
    handlers[name] = handler;
    return () => {};
  },
}));

const { api } = await import("./index");
const drop = () => handlers["files://dropped"]({ payload: null });

describe("opened files", () => {
  beforeEach(async () => {
    api.onOpenedFiles(() => {}, () => {});
    await Promise.resolve();
    await new Promise((done) => setTimeout(done));
    invoke.mockClear();
  });

  it("takes a drop to open it", () => {
    // Act
    drop();

    // Assert
    expect(invoke).toHaveBeenCalledWith("take_dropped_files");
  });

  it("leaves a drop to the screen that imports files", () => {
    // Arrange
    const stop = api.onFileDrop(() => {}, () => {});

    // Act
    drop();

    // Assert
    expect(invoke).not.toHaveBeenCalled();
    stop();
  });
});
