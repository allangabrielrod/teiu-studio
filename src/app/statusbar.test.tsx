// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("navigator", { userAgent: "Mac" });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { StatusBar } = await import("./Chrome");

it("offers no theme or language picker in the status bar", async () => {
  // Arrange
  const host = document.body.appendChild(document.createElement("div"));

  // Act
  await act(async () => createRoot(host).render(<StatusBar />));

  // Assert
  expect(host.querySelectorAll("select")).toHaveLength(0);
});
