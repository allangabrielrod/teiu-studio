// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../../ipc";

const api = vi.hoisted(() => ({ treeChildren: vi.fn(), schemaDiagram: vi.fn() }));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { DiagramScreen } = await import("./DiagramScreen");

const profile: Profile = {
  id: "a", name: "shop", host: "h", port: 1, database: "shop_dev", user: "u", ssl: "off", environment: "development", readOnly: false,
};

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<DiagramScreen />));
const schemas = (...names: string[]) => api.treeChildren.mockResolvedValue(names.map((label) => ({ label })));
const pick = (value: string) =>
  act(async () => {
    const select = host.querySelector("select")!;
    select.value = value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });

describe("DiagramScreen", () => {
  beforeEach(() => {
    api.treeChildren.mockReset();
    api.schemaDiagram.mockReset().mockResolvedValue({ tables: [], relations: [] });
    useApp.setState({ connections: [profile], activeId: "a", connected: { a: true }, databases: {}, treeVersion: {} });
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("starts with the public schema", async () => {
    // Arrange
    schemas("audit", "public");

    // Act
    await render();

    // Assert
    expect(api.schemaDiagram).toHaveBeenCalledWith("a", "shop_dev", "public");
  });

  it("starts with the first schema when there is no public one", async () => {
    // Arrange
    schemas("audit", "sales");

    // Act
    await render();

    // Assert
    expect(api.schemaDiagram).toHaveBeenCalledWith("a", "shop_dev", "audit");
  });

  it("reads the schema that is picked", async () => {
    // Arrange
    schemas("audit", "public");
    await render();

    // Act
    await pick("audit");

    // Assert
    expect(api.schemaDiagram).toHaveBeenLastCalledWith("a", "shop_dev", "audit");
  });

  it("asks for nothing without a connection", async () => {
    // Arrange
    useApp.setState({ connected: {} });

    // Act
    await render();

    // Assert
    expect(api.treeChildren).not.toHaveBeenCalled();
  });
});
