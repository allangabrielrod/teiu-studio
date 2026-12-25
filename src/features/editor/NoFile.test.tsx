// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const recentFiles = vi.fn();
const openRecentFile = vi.fn();
vi.mock("../../ipc", () => ({
  api: { recentFiles, openRecentFile },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { NoFile } = await import("./NoFile");

let host: HTMLElement;
let root: Root;
const button = (text: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === text)!;
const click = (text: string) => act(async () => button(text).click());

describe("no file open", () => {
  beforeEach(async () => {
    recentFiles.mockReset().mockResolvedValue([{ path: "/q/paid.sql", name: "paid.sql" }]);
    openRecentFile.mockReset();
    useApp.setState({ tabs: [], tabId: 0, screen: { name: "workspace" }, activeId: null, connections: [], toast: "" });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
    await act(async () => root.render(<NoFile />));
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("opens a recent file in a tab", async () => {
    // Arrange
    openRecentFile.mockResolvedValue({ status: "opened", path: "/q/paid.sql", name: "paid.sql", text: "SELECT 1" });

    // Act
    await click("paid.sql");

    // Assert
    expect(useApp.getState().tabs.map((t) => t.sql)).toEqual(["SELECT 1"]);
  });

  it("reads the list again when a recent file is gone", async () => {
    // Arrange
    openRecentFile.mockResolvedValue({ status: "refused", error: { message: "{0} was moved or deleted", args: ["paid.sql"] } });
    recentFiles.mockResolvedValue([]);

    // Act
    await click("paid.sql");

    // Assert
    expect(host.textContent).not.toContain("Recent files");
  });

  it("starts a new query", async () => {
    // Act
    await click("New query");

    // Assert
    expect(useApp.getState().tabs).toHaveLength(1);
  });
});
