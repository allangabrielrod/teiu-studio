// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const status = { kind: "appImage", choices: { defaultApp: false, openWith: false, menu: false } };
const systemIntegration = vi.fn(async () => status);
const applySystemIntegration = vi.fn(async () => status);
vi.mock("../../ipc", () => ({
  api: { systemIntegration, applySystemIntegration },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
vi.mock("../../app/platform", () => ({ isLinux: true }));
const storage = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (key: string) => storage.get(key) ?? null,
  setItem: (key: string, value: string) => storage.set(key, value),
});
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useIntegration } = await import("./store");
const { IntegrationScreen } = await import("./IntegrationScreen");

let host: HTMLElement;
let root: Root;
const press = (label: string) =>
  act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === label)!.click());

describe("first run system integration", () => {
  beforeEach(async () => {
    storage.clear();
    applySystemIntegration.mockClear();
    useIntegration.setState({ status: null, asking: false, busy: false, error: null });
    await useIntegration.getState().load();
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
    await act(async () => root.render(<IntegrationScreen />));
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("applies what is ticked", async () => {
    // Arrange
    await act(async () => host.querySelectorAll("input")[2].click());

    // Act
    await press("Apply");

    // Assert
    expect(applySystemIntegration).toHaveBeenCalledWith({ defaultApp: true, openWith: true, menu: false });
  });

  it("changes nothing on Not now", async () => {
    // Act
    await press("Not now");

    // Assert
    expect(applySystemIntegration).not.toHaveBeenCalled();
  });

  it("does not come back after Apply", async () => {
    // Arrange
    await press("Apply");

    // Act
    await act(() => useIntegration.getState().load());

    // Assert
    expect(useIntegration.getState().asking).toBe(false);
  });

  it("does not come back after Not now", async () => {
    // Arrange
    await press("Not now");

    // Act
    await act(() => useIntegration.getState().load());

    // Assert
    expect(useIntegration.getState().asking).toBe(false);
  });

  it("stays when the changes fail", async () => {
    // Arrange
    applySystemIntegration.mockRejectedValueOnce("denied");

    // Act
    await press("Apply");

    // Assert
    expect(useIntegration.getState().asking).toBe(true);
  });
});
