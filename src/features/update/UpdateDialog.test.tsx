// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const uncommittedWork = vi.fn(async () => false);
const installUpdateAndRestart = vi.fn(async () => {});
vi.mock("../../ipc", () => ({
  api: { uncommittedWork, installUpdateAndRestart, saveSession: async () => {}, clearSession: async () => {} },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useUpdate } = await import("./store");
const { UpdateCard } = await import("./UpdateCard");
const { UpdateDialog } = await import("./UpdateDialog");

const LOST = "Uncommitted or unsaved changes will be lost.";
const info = { version: "0.7.0", currentVersion: "0.6.0", notes: null, size: null };
const restart = (within: string) => [...document.querySelectorAll<HTMLButtonElement>(`${within} button`)].find((b) => b.textContent === "Restart now")!;

let host: HTMLElement;
let root: Root;

beforeEach(() => {
  vi.clearAllMocks();
  uncommittedWork.mockResolvedValue(false);
  useUpdate.setState({ status: "ready", info, dialog: false });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("the update dialog", () => {
  beforeEach(() => useUpdate.setState({ dialog: true }));

  it("warns of a transaction that a server says is open", async () => {
    // Arrange
    uncommittedWork.mockResolvedValue(true);

    // Act
    await act(async () => root.render(<UpdateDialog />));

    // Assert
    expect(document.body.textContent).toContain(LOST);
  });

  it("warns when the servers cannot be asked", async () => {
    // Arrange
    uncommittedWork.mockRejectedValue("broken");

    // Act
    await act(async () => root.render(<UpdateDialog />));

    // Assert
    expect(document.body.textContent).toContain(LOST);
  });

  it("does not warn when there is nothing to lose", async () => {
    // Act
    await act(async () => root.render(<UpdateDialog />));

    // Assert
    expect(document.body.textContent).not.toContain(LOST);
  });

  it("does not restart before the servers have answered", async () => {
    // Arrange
    uncommittedWork.mockReturnValue(new Promise(() => {}));

    // Act
    await act(async () => root.render(<UpdateDialog />));

    // Assert
    expect(restart(".dlg").disabled).toBe(true);
  });
});

describe.each(["ready", "onQuit"] as const)("Restart now in Settings, when %s", (status) => {
  beforeEach(async () => {
    useUpdate.setState({ status });
    await act(async () => root.render(<><UpdateCard /><UpdateDialog /></>));
  });

  it("does not restart by itself", async () => {
    // Act
    await act(async () => restart(".upcard").click());

    // Assert
    expect(installUpdateAndRestart).not.toHaveBeenCalled();
  });

  it("opens the dialog that says what would be lost", async () => {
    // Act
    await act(async () => restart(".upcard").click());

    // Assert
    expect(document.querySelector(".dlg")).not.toBeNull();
  });
});
