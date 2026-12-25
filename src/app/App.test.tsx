// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const profile = { id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false };
vi.mock("../ipc", () => ({
  api: { onOpenedFiles: () => () => {}, onFilesDragged: () => () => {}, listConnections: async () => [profile], listSaved: async () => ({ queries: [], folders: [] }), listBackups: async () => ({ folder: "", backups: [] }) },
  toDbError: (e: unknown) => ({ kind: "other", message: String(e) }),
}));
vi.mock("./screens", () => ({ screens: {} }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("navigator", { userAgent: "Mac" });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("./store");
const { App } = await import("./App");

let host: HTMLElement;
let root: Root;
const press = () => act(async () => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "t", metaKey: true })));

describe("new query tab shortcut", () => {
  beforeEach(async () => {
    useApp.setState({ screen: { name: "history" }, tabs: [{ id: 1, label: "query_1.sql", sql: "" }], tabId: 1, deleting: null });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
    await act(async () => root.render(<App />));
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("opens a new tab", async () => {
    // Act
    await press();

    // Assert
    expect(useApp.getState().tabs).toHaveLength(2);
  });

  it("goes to the workspace from another screen", async () => {
    // Act
    await press();

    // Assert
    expect(useApp.getState().screen.name).toBe("workspace");
  });

  it("does nothing while a connection is being edited", async () => {
    // Arrange
    await act(async () => useApp.setState({ screen: { name: "form", id: null } }));

    // Act
    await press();

    // Assert
    expect(useApp.getState().tabs).toHaveLength(1);
  });
});

describe("home screen", () => {
  beforeEach(async () => {
    useApp.setState({ screen: { name: "home" } });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  const render = () => act(async () => root.render(<App />));

  it("is shown to users who have connections", async () => {
    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("Recent connections");
  });

  it("is reached again from the top bar", async () => {
    // Arrange
    await render();
    await act(async () => useApp.setState({ screen: { name: "history" } }));

    // Act
    await act(async () => host.querySelector<HTMLButtonElement>('button[aria-label="Home"]')!.click());

    // Assert
    expect(useApp.getState().screen.name).toBe("home");
  });

  it("gives way to the first run screen without connections", async () => {
    // Arrange
    await render();

    // Act
    await act(async () => useApp.setState({ connections: [] }));

    // Assert
    expect(host.textContent).toContain("Add your first database");
  });

  it("opens the settings from the first run screen to choose a theme", async () => {
    // Arrange
    await render();
    await act(async () => useApp.setState({ connections: [] }));
    const button = [...host.querySelectorAll("button")].find((b) => b.textContent === "Choose a theme")!;

    // Act
    await act(async () => button.click());

    // Assert
    expect(useApp.getState().screen.name).toBe("settings");
  });
});
