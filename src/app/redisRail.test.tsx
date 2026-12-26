// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../ipc", () => ({ api: {}, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("./store");
const { Rail } = await import("./Chrome");

let host: HTMLElement;
let root: Root;

describe("the rail on a Redis connection", () => {
  beforeEach(async () => {
    const redis = { id: "r", name: "cache", engine: "redis" as const, host: "localhost", port: 6379, database: "0", user: "", ssl: "off" as const, environment: "development" as const, readOnly: false };
    useApp.setState({ connections: [redis], activeId: "r", keyConsole: true, screen: { name: "workspace" } });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
    await act(async () => root.render(<Rail />));
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("goes back from the console to the keys", async () => {
    // Act
    await act(async () => host.querySelector<HTMLButtonElement>('[aria-label="SQL workspace"]')!.click());

    // Assert
    expect(useApp.getState().keyConsole).toBe(false);
  });
});
