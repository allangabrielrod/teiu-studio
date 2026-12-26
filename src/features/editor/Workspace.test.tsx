// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({
  api: { recentFiles: vi.fn(async () => []) },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { Workspace } = await import("./Workspace");

let host: HTMLElement;
let root: Root;

describe("the workspace with no file open", () => {
  beforeEach(async () => {
    useApp.setState({ tabs: [], tabId: 0, screen: { name: "workspace" }, activeId: null, connections: [] });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
    await act(async () => root.render(<Workspace />));
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("has no + button above the New query button", () => {
    // Assert
    expect(host.querySelector('.addtab, [aria-label="New query tab"]')).toBeNull();
  });
});
