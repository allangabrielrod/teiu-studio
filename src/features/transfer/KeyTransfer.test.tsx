// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../../ipc";

const importKeys = vi.fn();
const onFileDrop = vi.fn(() => () => {});
vi.mock("../../ipc", () => ({ api: { importKeys, onFileDrop }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { KeyTransfer } = await import("./KeyTransfer");
const { useKeyTransfer } = await import("./keys");

const redis: Profile = { id: "r", name: "cache", engine: "redis", host: "localhost", port: 6379, database: "0", user: "", ssl: "off", environment: "development", readOnly: false };

let host: HTMLElement;
let root: Root;

const button = (label: string) => [...document.body.querySelectorAll("button")].find((b) => b.textContent === label)!;

async function show(profile: Profile) {
  useApp.setState({ connections: [profile], activeId: profile.id, connected: { [profile.id]: true }, writable: {}, databases: {} });
  useKeyTransfer.setState({ file: { token: "t", name: "keys.json", format: "json" }, running: null, pending: null, result: null });
  await act(async () => root.render(<KeyTransfer />));
}

beforeEach(() => {
  vi.clearAllMocks();
  importKeys.mockResolvedValue({ status: "needsConfirmation", existing: 1, names: ["cart:1"] });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("the import of keys", () => {
  it("asks before replacing keys that exist", async () => {
    // Arrange
    await show(redis);

    // Act
    await act(async () => button("Import file").click());

    // Assert
    expect(button("Replace keys")).toBeDefined();
  });

  it("replaces them only once confirmed", async () => {
    // Arrange
    await show(redis);
    await act(async () => button("Import file").click());

    // Act
    await act(async () => button("Replace keys").click());

    // Assert
    expect(importKeys).toHaveBeenLastCalledWith("r", "t", true);
  });

  it("cannot start on production before writing is enabled", async () => {
    // Act
    await show({ ...redis, environment: "production" });

    // Assert
    expect(button("Import file").disabled).toBe(true);
  });
});
