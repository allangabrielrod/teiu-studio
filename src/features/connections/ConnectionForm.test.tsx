// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";

const error = { kind: "connection", message: "db error", detail: null, hint: "Check the database name.", line: null };
vi.mock("../../ipc", () => ({ api: { testConnection: async () => Promise.reject(error) }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { ConnectionForm } = await import("./ConnectionForm");

it("shows what to check when the connection test fails", async () => {
  // Arrange
  const root = createRoot(document.body);
  await act(async () => root.render(<ConnectionForm id={null} />));
  const form = document.querySelector("form")!;
  form.reportValidity = () => true;

  // Act
  await act(async () => [...document.querySelectorAll("button")].find((b) => b.textContent === "Test connection")!.click());

  // Assert
  expect(document.body.textContent).toContain("Check the database name.");
});
