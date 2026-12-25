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

  it("starts with the dbo schema of SQL Server", async () => {
    // Arrange
    useApp.setState({ connections: [{ ...profile, engine: "sqlserver" }] });
    schemas("audit", "dbo");

    // Act
    await render();

    // Assert
    expect(api.schemaDiagram).toHaveBeenCalledWith("a", "shop_dev", "dbo");
  });

  it("starts with the schema of the Oracle user", async () => {
    // Arrange
    useApp.setState({ connections: [{ ...profile, engine: "oracle" }] });
    schemas("AUDIT", "U");

    // Act
    await render();

    // Assert
    expect(api.schemaDiagram).toHaveBeenCalledWith("a", "shop_dev", "U");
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

  describe("on a MySQL connection", () => {
    const mysql: Profile = { ...profile, engine: "mysql" };

    beforeEach(() => useApp.setState({ connections: [mysql] }));

    it("draws the current database", async () => {
      // Act
      await render();

      // Assert
      expect(api.schemaDiagram).toHaveBeenCalledWith("a", "shop_dev", "shop_dev");
    });

    it("offers no schema to pick", async () => {
      // Act
      await render();

      // Assert
      expect(host.querySelector("select")).toBeNull();
    });

    it("names the database once", async () => {
      // Arrange
      api.schemaDiagram.mockResolvedValue({ tables: [{ name: "orders", columns: [] }], relations: [] });

      // Act
      await render();

      // Assert
      expect(host.querySelector('[role="img"]')!.getAttribute("aria-label")).toBe("Entity diagram of shop_dev: 1 tables");
    });

    it("says that the database has no tables", async () => {
      // Act
      await render();

      // Assert
      expect(host.textContent).toContain("No tables in this database");
    });

    it("asks for a database when the connection has none", async () => {
      // Arrange
      useApp.setState({ connections: [{ ...mysql, database: "" }] });

      // Act
      await render();

      // Assert
      expect(host.textContent).toContain("Choose a database to see its diagram");
    });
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
