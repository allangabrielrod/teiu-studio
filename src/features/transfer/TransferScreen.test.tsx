import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("navigator", { userAgent: "Mac" });

const { TransferScreen } = await import("./TransferScreen");

const button = (html: string, label: string) => html.match(new RegExp(`<button([^>]*)>${label}</button>`))![1];

describe("TransferScreen", () => {
  it("keeps importing disabled", () => {
    // Act
    const html = renderToStaticMarkup(createElement(TransferScreen));

    // Assert
    expect(button(html, "Choose file")).toContain("disabled");
  });

  it("disables exporting when there is nothing to export", () => {
    // Act
    const html = renderToStaticMarkup(createElement(TransferScreen));

    // Assert
    expect(button(html, "Export file")).toContain("disabled");
  });
});
