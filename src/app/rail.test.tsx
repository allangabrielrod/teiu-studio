import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("navigator", { userAgent: "Mac" });
vi.mock("./screens", () => ({ screens: { workspace: { title: "SQL workspace", component: () => null } } }));

const { Rail } = await import("./Chrome");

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
});
