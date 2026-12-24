// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../ipc", () => ({ api: {}, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { screens } = await import("./screens");
const { themes } = await import("../theme");

let host: HTMLElement;
let root: Root;

describe("Settings, loaded on demand", () => {
  beforeEach(() => {
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("is registered and appears with the mascot of every theme already drawn", async () => {
    // Arrange
    const Settings = screens.settings!.component;

    // Act
    await act(async () => root.render(<Settings />));

    // Assert
    await vi.waitFor(() => expect(host.querySelectorAll(".theme-card svg")).toHaveLength(themes.length), { timeout: 5000 });
  });
});
