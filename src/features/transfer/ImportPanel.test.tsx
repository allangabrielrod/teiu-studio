// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PickedFile, Profile } from "../../ipc";

const importFile = vi.fn();
let drop: (file: PickedFile) => void;
vi.mock("../../ipc", () => ({
  api: {
    importFile,
    completion: vi.fn(async () => []),
    cancelImport: vi.fn(),
    onFileDrop: (onFile: typeof drop) => {
      drop = onFile;
      return () => {};
    },
  },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useImport } = await import("./import");
const { ImportPanel } = await import("./ImportPanel");

const connection: Profile = {
  id: "c", name: "shop", host: "localhost", port: 5432, database: "shop", user: "u",
  ssl: "off", environment: "development", readOnly: false,
};
const script: PickedFile = { token: "t1", name: "seed.sql", format: "sql" };

let host: HTMLElement;
let root: Root;
const render = () => act(async () => root.render(<ImportPanel />));
const button = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!;
const click = (element: HTMLElement) => act(async () => element.click());
const dropFile = (file: PickedFile) => act(async () => drop(file));
const connectTo = (profile: Profile) =>
  useApp.setState({ connections: [profile], activeId: "c", connected: { c: true }, writable: {}, completion: {} });

describe("ImportPanel", () => {
  beforeEach(() => {
    importFile.mockReset().mockResolvedValue({ status: "done", rows: 2, statements: 1 });
    useImport.setState({ file: null, running: false, pending: null, result: null });
    connectTo(connection);
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("warns that Oracle keeps what ran before DDL", async () => {
    // Arrange
    connectTo({ ...connection, engine: "oracle" });
    await render();

    // Act
    await dropFile(script);

    // Assert
    expect(host.textContent).toContain("Oracle commits before and after CREATE, ALTER, DROP and TRUNCATE");
  });

  it("shows the name of a dropped file", async () => {
    // Arrange
    await render();

    // Act
    await dropFile(script);

    // Assert
    expect(host.textContent).toContain("seed.sql");
  });

  it("does not offer views as import targets", async () => {
    // Arrange
    useApp.setState({
      completion: {
        c: [
          { schema: "public", table: "active_users", columns: [], view: true },
          { schema: "public", table: "users", columns: [], view: false },
        ],
      },
    });

    // Act
    await render();

    // Assert
    expect([...host.querySelectorAll("option")].map((o) => o.textContent)).toEqual(["public.users"]);
  });

  it("does not import a file just by dropping it", async () => {
    // Arrange
    await render();

    // Act
    await dropFile(script);

    // Assert
    expect(importFile).not.toHaveBeenCalled();
  });

  it("imports a script without a target table", async () => {
    // Arrange
    await render();
    await dropFile(script);

    // Act
    await click(button("Import file"));

    // Assert
    expect(importFile).toHaveBeenCalledWith("c", "t1", null, false);
  });

  it("says part of the file stayed, and not that nothing was imported", async () => {
    // Arrange
    importFile.mockRejectedValue({ kind: "sql", message: "x", detail: null, hint: null, line: null, partial: true });
    await render();
    await dropFile(script);

    // Act
    await click(button("Import file"));

    // Assert
    expect(host.querySelector("[role=alert] b")!.textContent).toBe("Part of the file was imported and stays in the database.");
  });

  it("warns that MySQL commits some statements of a script at once", async () => {
    // Arrange
    connectTo({ ...connection, engine: "mysql" });
    await render();

    // Act
    await dropFile(script);

    // Assert
    expect(host.textContent).toContain("a script that fails keeps them");
  });

  it("cannot import on a production connection that is not writable", async () => {
    // Arrange
    connectTo({ ...connection, environment: "production" });
    await render();

    // Act
    await dropFile(script);

    // Assert
    expect(button("Import file").disabled).toBe(true);
  });

  it("offers no way to write on a read-only connection", async () => {
    // Arrange
    connectTo({ ...connection, environment: "production", readOnly: true });

    // Act
    await render();

    // Assert
    expect(button("Enable writing")).toBeUndefined();
  });

  it("asks for the connection name before a destructive script on production", async () => {
    // Arrange
    connectTo({ ...connection, environment: "production" });
    useApp.setState({ writable: { c: true } });
    importFile.mockResolvedValue({
      status: "needsConfirmation", risks: [{ kind: "drop", object: "x", rows: null }], more: 0, sql: "DROP TABLE x;",
    });
    await render();
    await dropFile(script);

    // Act
    await click(button("Import file"));

    // Assert
    expect(button("Run anyway").disabled).toBe(true);
  });

  it("says that nothing was imported when it fails", async () => {
    // Arrange
    importFile.mockRejectedValue({ kind: "sql", message: "ERROR: bad", detail: null, hint: null, line: 3 });
    await render();
    await dropFile(script);

    // Act
    await click(button("Import file"));

    // Assert
    expect(host.querySelector('[role="alert"]')!.textContent).toBe("Nothing was imported.ERROR: badLine 3 of the file");
  });
});
