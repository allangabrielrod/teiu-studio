// @vitest-environment jsdom
import { act, StrictMode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { McpApproval } from "../../ipc";

const listenForApprovals = vi.fn();
const answerApproval = vi.fn();
vi.mock("../../ipc", () => ({
  mcp: { listenForApprovals, answerApproval },
  api: {},
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("navigator", { userAgent: "Mac" });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
// jsdom has no modal dialogs.
HTMLDialogElement.prototype.showModal = function () {
  this.open = true;
};
HTMLDialogElement.prototype.close = function () {
  this.open = false;
};

const { useApp } = await import("../../app/store");
const { ApprovalDialog, ARM_DELAY } = await import("./ApprovalDialog");

let host: HTMLElement;
let root: Root;
let show: (approval: McpApproval) => void;
let close: (id: string) => void;
const stop = vi.fn();

const request = (over: Partial<McpApproval> = {}): McpApproval => ({
  id: "1",
  assistant: "Claude",
  connection: "shop",
  database: "shop_dev",
  engine: "postgres",
  environment: "development",
  tool: "run_write",
  statement: "UPDATE orders SET status = 'shipped'",
  rows: null,
  expiresAt: Date.now() + 60_000,
  ...over,
});

const arrive = (over?: Partial<McpApproval>) => act(async () => show(request(over)));
const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
const dialog = () => host.querySelector("dialog");
const button = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!;
const click = (name: string) => act(async () => button(name).click());
const press = async (key: string, target: Element = dialog()!) => {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
  await act(async () => void target.dispatchEvent(event));
  return event;
};

beforeEach(async () => {
  vi.useFakeTimers();
  useApp.setState({ language: "en-US", toast: "", searching: false });
  answerApproval.mockReset().mockResolvedValue(true);
  stop.mockReset();
  listenForApprovals.mockReset().mockImplementation(async (shown, closed) => {
    show = shown;
    close = closed;
    return stop;
  });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await act(async () => root.render(<ApprovalDialog />));
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.useRealTimers();
});

describe("approval of an assistant's request", () => {
  it("shows nothing while no request waits", () => {
    // Assert
    expect(dialog()).toBeNull();
  });

  it("says that a change is wanted", async () => {
    // Act
    await arrive();

    // Assert
    expect(host.querySelector("h2")!.textContent).toBe("Claude wants to change data");
  });

  it("says that a read is wanted", async () => {
    // Act
    await arrive({ tool: "run_read" });

    // Assert
    expect(host.querySelector("h2")!.textContent).toBe("Claude wants to read data");
  });

  it("shows the whole request", async () => {
    // Arrange
    const statement = `SELECT 1\n${"\n".repeat(500)}${"x".repeat(5000)} end`;

    // Act
    await arrive({ statement });

    // Assert
    expect(host.querySelector("pre")!.textContent).toBe(statement);
  });

  it("writes out characters that would hide or reorder text", async () => {
    // Act
    await arrive({ statement: "a\u202Eb\u200Bc\u0000d\u00A0e\u3164f\u{E0041}g\rh" });

    // Assert
    expect(host.querySelector("pre")!.textContent).toBe("aU+202EbU+200BcU+0000dU+00A0eU+3164fU+E0041gU+000Dh");
  });

  it("keeps line breaks and tabs as they are", async () => {
    // Act
    await arrive({ statement: "a\r\n\tb c" });

    // Assert
    expect(host.querySelector("pre")!.textContent).toBe("a\n\tb c");
  });

  it("shows the number of rows when it is known", async () => {
    // Act
    await arrive({ rows: 3 });

    // Assert
    expect(host.textContent).toContain("Rows it would change: 3");
  });

  it("keeps Allow once off when the request has just appeared", async () => {
    // Act
    await arrive();

    // Assert
    expect(button("Allow once").disabled).toBe(true);
  });

  it("allows the request shown", async () => {
    // Arrange
    await arrive();
    await wait(ARM_DELAY);

    // Act
    await click("Allow once");

    // Assert
    expect(answerApproval).toHaveBeenCalledExactlyOnceWith("1", true);
  });

  it("denies the request shown", async () => {
    // Arrange
    await arrive();

    // Act
    await click("Deny");

    // Assert
    expect(answerApproval).toHaveBeenCalledExactlyOnceWith("1", false);
  });

  it("denies when nobody answers in time", async () => {
    // Arrange
    await arrive();

    // Act
    await wait(60_000);

    // Assert
    expect(answerApproval).toHaveBeenCalledExactlyOnceWith("1", false);
  });

  it("counts down the seconds left", async () => {
    // Arrange
    await arrive();

    // Act
    await wait(18_000);

    // Assert
    expect(host.textContent).toContain("No answer in 42 s means deny.");
  });

  it("denies on Escape", async () => {
    // Arrange
    await arrive();
    await wait(ARM_DELAY);

    // Act
    await press("Escape");

    // Assert
    expect(answerApproval).toHaveBeenCalledExactlyOnceWith("1", false);
  });

  it("stops Enter from pressing Allow once", async () => {
    // Arrange
    await arrive();
    await wait(ARM_DELAY);

    // Act
    const event = await press("Enter", button("Allow once"));

    // Assert
    expect(event.defaultPrevented).toBe(true);
  });

  it("takes the focus without putting it on a button", async () => {
    // Act
    await arrive();

    // Assert
    expect(document.activeElement).toBe(dialog());
  });

  it("closes when the request is withdrawn", async () => {
    // Arrange
    await arrive();

    // Act
    await act(async () => close("1"));

    // Assert
    expect(dialog()).toBeNull();
  });

  it("shows one request at a time, the oldest first", async () => {
    // Arrange
    await arrive({ id: "2", statement: "second", expiresAt: Date.now() + 50_000 });

    // Act
    await arrive({ id: "1", statement: "first", expiresAt: Date.now() + 40_000 });

    // Assert
    expect([...host.querySelectorAll("pre")].map((p) => p.textContent)).toEqual(["first"]);
  });

  it("does not let a second click approve the next request", async () => {
    // Arrange
    await arrive();
    await arrive({ id: "2" });
    await wait(ARM_DELAY);
    await click("Allow once");

    // Act
    await click("Allow once");

    // Assert
    expect(answerApproval).toHaveBeenCalledExactlyOnceWith("1", true);
  });

  it("turns Allow once off again when the window gets the focus", async () => {
    // Arrange
    await arrive();
    await wait(ARM_DELAY);

    // Act
    await act(async () => void window.dispatchEvent(new Event("focus")));

    // Assert
    expect(button("Allow once").disabled).toBe(true);
  });

  it("tries to deny when allowing fails", async () => {
    // Arrange
    answerApproval.mockRejectedValueOnce("broken");
    await arrive();
    await wait(ARM_DELAY);

    // Act
    await click("Allow once");

    // Assert
    expect(answerApproval).toHaveBeenLastCalledWith("1", false);
  });

  it("says that an allowed request that was over did not run", async () => {
    // Arrange
    answerApproval.mockResolvedValue(false);
    await arrive();
    await wait(ARM_DELAY);

    // Act
    await click("Allow once");

    // Assert
    expect(useApp.getState().toast).toBe("The request was no longer waiting, so it did not run.");
  });

  it("closes the command search", async () => {
    // Arrange
    useApp.setState({ searching: true });

    // Act
    await arrive();

    // Assert
    expect(useApp.getState().searching).toBe(false);
  });

  it("stops listening when it goes away", async () => {
    // Act
    await act(async () => root.render(null));

    // Assert
    expect(stop).toHaveBeenCalledOnce();
  });

  it("starts again only after the previous listener has stopped", async () => {
    // Arrange
    await act(async () => root.render(null));
    const order: string[] = [];
    stop.mockImplementation(async () => void order.push("stop"));
    listenForApprovals.mockImplementation(async () => {
      order.push("listen");
      return stop;
    });

    // Act
    await act(async () => root.render(<StrictMode><ApprovalDialog /></StrictMode>));

    // Assert
    expect(order).toEqual(["listen", "stop", "listen"]);
  });

  it("highlights the request without changing its text", async () => {
    // Arrange
    const statement = "DELETE FROM a /* b */ WHERE c = 'd\u202E'";

    // Act
    await arrive({ statement });

    // Assert
    const shown = dialog()!.querySelector("pre")!;
    expect(shown.textContent).toBe("DELETE FROM a /* b */ WHERE c = 'dU+202E'");
  });
});
