// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { RunProfile } = await import("./RunProfile");

describe("RunProfile", () => {
  it("offers the profiler on a MySQL connection", () => {
    // Arrange
    useApp.setState({
      connections: [{ id: "a", name: "a", engine: "mysql", host: "h", port: 3306, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
      activeId: "a",
    });
    const host = document.createElement("div");
    const root = createRoot(host);

    // Act
    act(() => root.render(<RunProfile run={undefined} />));

    // Assert
    expect(host.textContent).toContain("Open profiler");
  });
});
