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

  it("asks for the master name of a Sentinel", async () => {
    // Act
    await act(async () => button("Sentinel").click());

    // Assert
    expect(field("Sentinel master name").value).toBe("mymaster");
  });

  it("moves to the Sentinel port", async () => {
    // Act
    await act(async () => button("Sentinel").click());

    // Assert
    expect(field("Port").value).toBe("26379");
  });

  it("keeps a cluster on database 0", async () => {
    // Act
    await act(async () => button("Cluster").click());

    // Assert
    expect(field("Database number").disabled).toBe(true);
  });
});
