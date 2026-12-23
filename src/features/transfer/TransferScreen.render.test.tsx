// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({
  api: { onFileDrop: () => () => {} },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { TransferScreen } = await import("./TransferScreen");

describe("TransferScreen", () => {
  it("opens when no connection has a table list", async () => {
    // Arrange
    const host = document.body.appendChild(document.createElement("div"));
    const root = createRoot(host);

    // Act
    await act(async () => root.render(<TransferScreen />));

    // Assert
    expect(host.textContent).toContain("Choose file");
  });
});
