// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const testConnection = vi.fn(async () => {});
const pickKeyFile = vi.fn(async (): Promise<string | null> => null);
vi.mock("../../ipc", () => ({ api: { testConnection, pickKeyFile }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { ConnectionForm } = await import("./ConnectionForm");

const roots: Root[] = [];
afterEach(() => {
  act(() => roots.splice(0).forEach((root) => root.unmount()));
  document.body.innerHTML = "";
});

const button = (name: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === name)!;
const click = (element: HTMLElement) => act(async () => element.click());
const field = (label: string) => [...document.querySelectorAll("label")].find((l) => l.textContent === label)?.querySelector("input");
const keyFile = () => document.querySelector<HTMLInputElement>("#ssh-key-file");
const type = (input: HTMLInputElement, value: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });

beforeEach(async () => {
  testConnection.mockClear();
  pickKeyFile.mockReset();
  const root = createRoot(document.body);
  roots.push(root);
  await act(async () => root.render(<ConnectionForm id={null} />));
  document.querySelector("form")!.reportValidity = () => true;
  await click([...document.querySelectorAll("label")].find((l) => l.textContent === "Connect through an SSH tunnel")!.querySelector("input")!);
});

it("fills the key file with the one chosen in the dialog", async () => {
  // Arrange
  pickKeyFile.mockResolvedValue("/keys/id_ed25519");

  // Act
  await click(button("Choose a key file"));

  // Assert
  expect(keyFile()!.value).toBe("/keys/id_ed25519");
});

it("keeps the typed key file when the dialog is dismissed", async () => {
  // Arrange
  pickKeyFile.mockResolvedValue(null);
  await type(keyFile()!, "~/.ssh/id");

  // Act
  await click(button("Choose a key file"));

  // Assert
  expect(keyFile()!.value).toBe("~/.ssh/id");
});

it("asks for no key when signing in with the agent", async () => {
  // Act
  await click(button("SSH agent"));

  // Assert
  expect(keyFile()).toBeNull();
});

it("sends the typed SSH password as the SSH password", async () => {
  // Arrange
  await click(button("Password"));
  await type(field("SSH password")!, "secret");

  // Act
  await click(button("Test connection"));

  // Assert
  expect(testConnection).toHaveBeenCalledWith(expect.anything(), "", null, "secret");
});

it("does not send a passphrase typed before changing to password sign-in", async () => {
  // Arrange
  await type(field("Key passphrase")!, "unlock");
  await click(button("Password"));

  // Act
  await click(button("Test connection"));

  // Assert
  expect(testConnection).toHaveBeenCalledWith(expect.anything(), "", null, "");
});
