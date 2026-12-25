import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("navigator", { userAgent: "Mac" });
vi.mock("./screens", () => ({ screens: { workspace: { title: "SQL workspace", component: () => null }, backup: { title: "Backup and restore", component: () => null } } }));

const { Rail } = await import("./Chrome");
const { useApp } = await import("./store");

const button = (html: string, label: string) => html.match(new RegExp(`<button[^>]*aria-label="${label}"[^>]*>`))![0];

describe("Rail", () => {
  it("enables a tool whose screen is registered", () => {
    // Act
    const html = renderToStaticMarkup(createElement(Rail));

    // Assert
    expect(button(html, "SQL workspace")).not.toContain("disabled");
  });

  it("disables a tool that has no screen", () => {
    // Act
    const html = renderToStaticMarkup(createElement(Rail));

    // Assert
    expect(button(html, "History")).toContain("disabled");
  });

  it("says why Oracle has no backup", () => {
    // Arrange
    const connection = { id: "o", name: "shop", engine: "oracle" as const, host: "h", port: 1521, database: "ORCL", user: "u", ssl: "off" as const, environment: "development" as const, readOnly: false };
    // Rendering to text reads the store's initial state.
    Object.assign(useApp.getInitialState(), { connections: [connection], activeId: "o" });

    // Act
    const html = renderToStaticMarkup(createElement(Rail));

    // Assert
    expect(html).toContain("Oracle backups are made on the server, with Data Pump or RMAN");
  });
});
