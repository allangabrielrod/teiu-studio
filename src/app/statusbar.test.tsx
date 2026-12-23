// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { version } from "../../package.json";
import type { Profile } from "../ipc";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("navigator", { userAgent: "Mac" });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("./store");
const { StatusBar } = await import("./Chrome");

const connection: Profile = { id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false };
const connectTo = (profile: Profile, writable: Record<string, boolean> = {}) =>
  useApp.setState({ connections: [profile], activeId: "a", connected: { a: true }, writable });

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<StatusBar />));

describe("status bar", () => {
  beforeEach(() => {
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("shows the app's version", async () => {
    // Act
    await render();

    // Assert
    expect(host.textContent).toContain(`Teiú Studio ${version}`);
  });

  it("offers no theme or language picker", async () => {
    // Act
    await render();

    // Assert
    expect(host.querySelectorAll("select")).toHaveLength(0);
  });

  it("says that a development connection can write", async () => {
    // Arrange
    connectTo(connection);

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("Read and write");
  });

  it("says that production is read-only until writing is enabled", async () => {
    // Arrange
    connectTo({ ...connection, environment: "production" });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("Read-only");
  });

  it("says that production can write once writing is enabled", async () => {
    // Arrange
    connectTo({ ...connection, environment: "production" }, { a: true });

    // Act
    await render();

    // Assert
    expect(host.textContent).toContain("Read and write");
  });
});
