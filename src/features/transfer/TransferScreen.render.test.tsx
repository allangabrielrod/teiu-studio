// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({
  api: { onFileDrop: () => () => {} },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { TransferScreen } = await import("./TransferScreen");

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

describe("TransferScreen", () => {
  it("opens when no connection has a table list", async () => {
    // Arrange
    const host = document.body.appendChild(document.createElement("div"));
    const root = mount(host);

    // Act
    await act(async () => root.render(<TransferScreen />));

    // Assert
    expect(host.textContent).toContain("Choose file");
  });
});
