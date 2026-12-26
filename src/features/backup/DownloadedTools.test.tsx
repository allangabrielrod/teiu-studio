// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = { listDownloadedTools: vi.fn(), removeDownloadedTools: vi.fn() };
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useTools } = await import("./tools");
const { DownloadedTools } = await import("./ToolDownload");

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<DownloadedTools />));

beforeEach(() => {
  vi.clearAllMocks();
  api.listDownloadedTools.mockResolvedValue([{ id: "postgres-17.12.0", size: 10 }]);
  api.removeDownloadedTools.mockResolvedValue(undefined);
  useApp.setState({ activeId: null, connected: {} });
  useTools.setState({ installed: [], offer: null, downloading: null, failure: null });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("the downloaded tools in Settings", () => {
  it("lists what was downloaded", async () => {
    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("postgres-17.12.0");
  });

  it("says when nothing was downloaded", async () => {
    // Arrange
    api.listDownloadedTools.mockResolvedValue([]);

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("Nothing has been downloaded.");
  });

  it("removes downloaded tools", async () => {
    // Arrange
    await render();

    // Act
    await act(async () => host.querySelector("button")!.click());

    // Assert
    expect(api.removeDownloadedTools).toHaveBeenCalledWith("postgres-17.12.0");
  });
});
