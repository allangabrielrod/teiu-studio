// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Risk } from "../../ipc";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("navigator", { userAgent: "Mac" });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { ConfirmDialog } = await import("./ConfirmDialog");

let host: HTMLElement;
let root: Root;

const show = (risk: Risk) => act(async () => root.render(<ConfirmDialog sql="x" risks={[risk]} onConfirm={() => {}} onCancel={() => {}} />));

describe("confirmation of a risky statement", () => {
  beforeEach(() => {
    useApp.setState({
      language: "en-US",
      connections: [{ id: "a", name: "a", host: "h", port: 5432, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false }],
      activeId: "a",
    });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("says that a MERGE deletes rows", async () => {
    // Act
    await show({ kind: "mergeDelete", object: "t", rows: null });

    // Assert
    expect(host.textContent).toContain("Deletes the rows of t that the MERGE matches.");
  });

  it("says that a column is rewritten", async () => {
    // Act
    await show({ kind: "rewrite", object: "t", rows: null });

    // Assert
    expect(host.textContent).toContain("Rewrites a column of t");
  });

  it("writes the row estimate in the language of the app", async () => {
    // Arrange
    useApp.setState({ language: "pt-BR" });

    // Act
    await show({ kind: "deleteAll", object: "t", rows: 1234567 });

    // Assert
    expect(host.textContent).toContain("1.234.567");
  });

  it("highlights the statement without changing its text", async () => {
    // Arrange
    const sql = "DELETE FROM a /* b */\r\n\tWHERE c = 'd\u202E';";

    // Act
    await act(async () => root.render(<ConfirmDialog sql={sql} risks={[]} onConfirm={() => {}} onCancel={() => {}} />));

    // Assert
    expect(document.querySelector("pre")!.textContent).toBe(sql);
  });
});
