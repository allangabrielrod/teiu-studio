// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { KeyDetails, Profile } from "../../ipc";

const scanKeys = vi.fn();
const readKey = vi.fn();
const deleteKey = vi.fn();
const saveKey = vi.fn();
const createKey = vi.fn();
vi.mock("../../ipc", () => ({ api: { scanKeys, readKey, deleteKey, saveKey, createKey }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { KeysScreen } = await import("./KeysScreen");
const { useKeyDraft } = await import("./edit");
const { usePreferences, defaults } = await import("../settings/preferences");

const redis: Profile = { id: "r", name: "cache", engine: "redis", host: "localhost", port: 6379, database: "0", user: "", ssl: "off", environment: "development", readOnly: false };
const cart: KeyDetails = { key: "cart:1", kind: "list", ttl: 7200, value: { type: "list", items: ["a", "b"] }, truncated: false, binary: false };

let host: HTMLElement;
let root: Root;

const button = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label)!;
const click = (element: Element) => act(async () => (element as HTMLButtonElement).click());
const type = (input: HTMLInputElement, value: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });

async function show(profile: Profile) {
  useApp.setState({ connections: [profile], activeId: profile.id, connected: { [profile.id]: true }, writable: {}, databases: {} });
  await act(async () => root.render(<KeysScreen />));
}

async function showKey(profile: Profile) {
  await show(profile);
  await click(host.querySelector(".key-item")!);
}

beforeEach(() => {
  vi.clearAllMocks();
  useKeyDraft.setState({ draft: null });
  usePreferences.setState({ values: defaults });
  scanKeys.mockResolvedValue({ keys: [{ key: "cart:1", kind: "list" }], cursor: null });
  readKey.mockResolvedValue(cart);
  deleteKey.mockResolvedValue(undefined);
  createKey.mockResolvedValue(undefined);
  saveKey.mockResolvedValue({ status: "needsConfirmation", removed: 1 });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.useRealTimers();
});

describe("the keys screen", () => {
  it("lists every key on opening", async () => {
    // Act
    await show(redis);

    // Assert
    expect(scanKeys).toHaveBeenCalledWith("r", "*", null);
  });

  it("shows the value and expiry of the key picked", async () => {
    // Arrange
    await show(redis);

    // Act
    await click(host.querySelector(".key-item")!);

    // Assert
    expect(host.querySelector(".bar")!.textContent + host.querySelector("pre")!.textContent).toContain("expires: 2 h");
  });

  it("goes on from the cursor when asked for more", async () => {
    // Arrange
    scanKeys.mockResolvedValue({ keys: [], cursor: "42" });
    await show(redis);

    // Act
    await click(button("Load more"));

    // Assert
    expect(scanKeys).toHaveBeenLastCalledWith("r", "*", "42");
  });

  it("asks before deleting a key", async () => {
    // Arrange
    await showKey(redis);

    // Act
    await click(button("Delete"));

    // Assert
    expect(deleteKey).not.toHaveBeenCalled();
  });

  it("deletes the key once confirmed", async () => {
    // Arrange
    await showKey(redis);
    await click(button("Delete"));

    // Act
    await click(button("Delete key"));

    // Assert
    expect(deleteKey).toHaveBeenCalledWith("r", "cart:1", true);
  });

  it("disables writing on a read-only connection", async () => {
    // Act
    await showKey({ ...redis, readOnly: true });

    // Assert
    expect(["Change expiry", "Delete", "Edit value"].map((label) => button(label).disabled)).toEqual([true, true, true]);
  });

  it("opens production read-only", async () => {
    // Act
    await showKey({ ...redis, environment: "production" });

    // Assert
    expect(button("Delete").disabled).toBe(true);
  });

  it("needs the connection name to delete in production", async () => {
    // Arrange
    await showKey({ ...redis, environment: "production" });
    await act(async () => useApp.setState({ writable: { r: true } }));
    await click(button("Delete"));

    // Act
    await type(host.querySelector<HTMLInputElement>(".dlg input")!, "cach");

    // Assert
    expect(button("Delete key").disabled).toBe(true);
  });

  it("asks before saving an edit that drops elements", async () => {
    // Arrange
    await showKey(redis);
    await click(button("Edit value"));
    await click(host.querySelector('[aria-label="Remove row 1"]')!);

    // Act
    await click(button("Save changes"));

    // Assert
    expect(host.textContent).toContain("Saving removes 1 elements from this key.");
  });

  it("does not offer to edit a value that was cut", async () => {
    // Arrange
    readKey.mockResolvedValue({ ...cart, truncated: true });

    // Act
    await showKey(redis);

    // Assert
    expect(button("Edit value").disabled).toBe(true);
  });

  it("edits a value where it is shown, without a dialog", async () => {
    // Arrange
    await showKey(redis);

    // Act
    await click(button("Edit value"));

    // Assert
    expect([!!host.querySelector(".redit"), !!host.querySelector('[role="dialog"]')]).toEqual([true, false]);
  });

  it("asks before discarding what was typed", async () => {
    // Arrange
    await showKey(redis);
    await click(button("Edit value"));
    await type(host.querySelector<HTMLInputElement>('[aria-label="Item 1"]')!, "z");

    // Act
    await click(button("Cancel"));

    // Assert
    expect(host.textContent).toContain("Discard your changes?");
  });

  it("keeps the edit when the screen is left and opened again", async () => {
    // Arrange
    await showKey(redis);
    await click(button("Edit value"));
    await type(host.querySelector<HTMLInputElement>('[aria-label="Item 1"]')!, "z");
    await act(async () => root.render(<></>));

    // Act
    await show(redis);

    // Assert
    expect(host.querySelector<HTMLInputElement>('[aria-label="Item 1"]')?.value).toBe("z");
  });

  it("reads the list again at the interval picked", async () => {
    // Arrange
    vi.useFakeTimers();
    usePreferences.setState({ values: { ...usePreferences.getState().values, keysRefresh: 5 } });
    await show(redis);
    scanKeys.mockClear();

    // Act
    await act(() => vi.advanceTimersByTimeAsync(5000));

    // Assert
    expect(scanKeys).toHaveBeenCalledTimes(1);
  });

  it("does not refresh while a value is edited", async () => {
    // Arrange
    vi.useFakeTimers();
    usePreferences.setState({ values: { ...usePreferences.getState().values, keysRefresh: 5 } });
    await showKey(redis);
    await click(button("Edit value"));
    scanKeys.mockClear();

    // Act
    await act(() => vi.advanceTimersByTimeAsync(5000));

    // Assert
    expect(scanKeys).not.toHaveBeenCalled();
  });

  const startNewKey = async (profile: Profile) => {
    await show(profile);
    await click(button("+ New key"));
    await type(host.querySelector<HTMLInputElement>('.knew input[placeholder="user:1002"]')!, "cart:2");
  };
  const pickType = (value: string) =>
    act(async () => {
      const select = host.querySelector<HTMLSelectElement>(".knew select")!;
      Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")!.set!.call(select, value);
      select.dispatchEvent(new Event("change", { bubbles: true }));
    });

  it("creates a key with what was typed", async () => {
    // Arrange
    await startNewKey(redis);
    await pickType("set");
    await type(host.querySelector<HTMLInputElement>('input[aria-label="Member 1"]')!, "red");

    // Act
    await click(button("Create key"));

    // Assert
    expect(createKey).toHaveBeenCalledWith("r", "cart:2", { type: "set", members: ["red"] }, null);
  });

  it("does not create a key named like one listed", async () => {
    // Arrange
    await startNewKey(redis);
    await pickType("set");
    await type(host.querySelector<HTMLInputElement>('input[aria-label="Member 1"]')!, "red");

    // Act
    await type(host.querySelector<HTMLInputElement>('.knew input[placeholder="user:1002"]')!, "cart:1");

    // Assert
    expect(button("Create key").disabled).toBe(true);
  });

  it("does not offer a new key on a read-only connection", async () => {
    // Act
    await show({ ...redis, readOnly: true });

    // Assert
    expect(button("+ New key").disabled).toBe(true);
  });

  it("opens the editor on a new element from the value shown", async () => {
    // Arrange
    await showKey(redis);

    // Act
    await click(button("+ Add item"));

    // Assert
    expect(document.activeElement).toBe(host.querySelector('input[aria-label="Item 3"]'));
  });

  it("turns auto refresh back on at the interval picked before", async () => {
    // Arrange
    usePreferences.setState({ values: { ...defaults, keysInterval: 10 } });
    await show(redis);

    // Act
    await click(host.querySelector('[role="switch"]')!);

    // Assert
    expect(usePreferences.getState().values.keysRefresh).toBe(10);
  });
});
