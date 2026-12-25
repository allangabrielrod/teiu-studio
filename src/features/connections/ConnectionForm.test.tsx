// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";

const error = { kind: "connection", message: "db error", detail: null, hint: "Check the database name.", line: null };
const testConnection = vi.fn(async (..._: unknown[]) => Promise.reject(error));
vi.mock("../../ipc", () => ({ api: { testConnection }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { ConnectionForm } = await import("./ConnectionForm");

const roots: Root[] = [];
const mount = (host: Element) => {
  const root = createRoot(host);
  roots.push(root);
  return root;
};
afterEach(() => {
  act(() => roots.splice(0).forEach((root) => root.unmount()));
  document.body.innerHTML = "";
});

it("shows what to check when the connection test fails", async () => {
  // Arrange
  const root = mount(document.body);
  await act(async () => root.render(<ConnectionForm id={null} />));
  const form = document.querySelector("form")!;
  form.reportValidity = () => true;

  // Act
  await act(async () => [...document.querySelectorAll("button")].find((b) => b.textContent === "Test connection")!.click());

  // Assert
  expect(document.body.textContent).toContain("Check the database name.");
});

const press = (label: string) =>
  act(async () => [...document.querySelectorAll("button")].find((b) => b.textContent === label)!.click());

it("offers SQL Server authentication only", async () => {
  // Arrange
  const root = mount(document.body);
  await act(async () => root.render(<ConnectionForm id={null} />));

  // Act
  await press("SQL Server");

  // Assert
  const offered = [...document.querySelectorAll<HTMLButtonElement>('[aria-label="Authentication"] button')];
  expect(offered.filter((b) => !b.disabled).map((b) => b.textContent)).toEqual(["SQL Server"]);
});

it("asks Cassandra for contact points, a datacenter and a keyspace", async () => {
  // Arrange
  const root = mount(document.body);
  await act(async () => root.render(<ConnectionForm id={null} />));

  // Act
  await press("Cassandra");

  // Assert
  const labels = [...document.querySelectorAll("label.field")].map((l) => l.textContent);
  expect(labels).toEqual(expect.arrayContaining(["Contact points", "Local datacenter", "Keyspace"]));
});

it("sends a MongoDB connection string as the secret, not in the profile", async () => {
  // Arrange
  const root = mount(document.body);
  await act(async () => root.render(<ConnectionForm id={null} />));
  await press("MongoDB");
  const input = document.querySelector<HTMLInputElement>('input[placeholder="mongodb://"]')!;
  const type = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  await act(async () => {
    type.call(input, "mongodb://app:s3cret@db.example.com");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  document.querySelector("form")!.reportValidity = () => true;
  testConnection.mockClear();

  // Act
  await press("Test connection");

  // Assert
  const [profile, secret] = testConnection.mock.calls[0];
  expect([JSON.stringify(profile).includes("s3cret"), secret]).toEqual([false, "mongodb://app:s3cret@db.example.com"]);
});

it("asks for no host or port when an Oracle connection is made by TNS name", async () => {
  // Arrange
  const root = mount(document.body);
  await act(async () => root.render(<ConnectionForm id={null} />));
  await press("Oracle");

  // Act
  await press("TNS");

  // Assert
  const labels = [...document.querySelectorAll("label.field")].map((l) => l.textContent);
  expect(labels).toEqual(["Connection name", "TNS name or descriptor", "Wallet folder", "User", "Password"]);
});
