// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const slowLog = vi.fn();
vi.mock("../../ipc", () => ({ api: { slowLog }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { SlowLogScreen } = await import("./SlowLog");

let host: HTMLElement;
let root: Root;

const command = (text: string) => ({ at: 1, micros: 20000, command: text, client: "127.0.0.1:5", node: null });

async function show(commands: ReturnType<typeof command>[]) {
  slowLog.mockResolvedValue({ thresholdMicros: 10000, commands });
  await act(async () => root.render(<SlowLogScreen id="r" />));
}

const copy = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Copy to editor");

beforeEach(() => {
  vi.clearAllMocks();
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("the slow log screen", () => {
  it("lists the slow commands of the server", async () => {
    // Act
    await show([command("HGETALL cart:1")]);

    // Assert
    expect(host.querySelector("tbody")!.textContent).toContain("HGETALL cart:1");
  });

  it("takes a command to the console", async () => {
    // Arrange
    await show([command("HGETALL cart:1")]);

    // Act
    await act(async () => copy()!.click());

    // Assert
    expect(useApp.getState().keyConsole).toBe(true);
  });

  it("does not offer to run a command whose secret is hidden", async () => {
    // Act
    await show([command("AUTH <redacted>")]);

    // Assert
    expect(copy()).toBeUndefined();
  });
});
