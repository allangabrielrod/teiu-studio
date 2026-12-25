// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { ConnectionForm } = await import("./ConnectionForm");

let host: HTMLElement;
let root: Root;

const button = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label)!;
const field = (label: string) => [...host.querySelectorAll("label.field")].find((l) => l.textContent === label)!.querySelector("input")!;

beforeEach(async () => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await act(async () => root.render(<ConnectionForm id={null} />));
  await act(async () => button("Redis").click());
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("the form of a Redis connection", () => {
  it("starts on database 0", () => {
    // Act
    const value = field("Database number").value;

    // Assert
    expect(value).toBe("0");
  });

  it("does not require a user", () => {
    // Act
    const required = field("User (optional)").required;

    // Assert
    expect(required).toBe(false);
  });

  it("does not offer the modes that are not supported", () => {
    // Act
    const disabled = ["Sentinel", "Cluster"].map((name) => button(name).disabled);

    // Assert
    expect(disabled).toEqual([true, true]);
  });
});
