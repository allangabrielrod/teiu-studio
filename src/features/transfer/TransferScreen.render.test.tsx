// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({
  api: { onFileDrop: () => () => {} },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { TransferScreen } = await import("./TransferScreen");
const { useApp } = await import("../../app/store");

const roots: Root[] = [];
const mount = (host: Element) => {
  const root = createRoot(host);
  roots.push(root);
  return root;
};
afterEach(() => {
  act(() => roots.splice(0).forEach((root) => root.unmount()));
  document.body.innerHTML = "";
});

describe("TransferScreen", () => {
  it("opens when no connection has a table list", async () => {
    // Arrange
    const host = document.body.appendChild(document.createElement("div"));
    const root = mount(host);

    // Act
    await act(async () => root.render(<TransferScreen />));

    // Assert
    expect(host.textContent).toContain("Choose file");
  });

  it("offers SQL inserts for a SQL Server connection", async () => {
    // Arrange
    useApp.setState({
      connections: [{ id: "s", name: "shop", engine: "sqlserver", host: "h", port: 1, database: "shop_dev", user: "u", ssl: "off", environment: "development", readOnly: false }],
      activeId: "s",
    });
    const host = document.body.appendChild(document.createElement("div"));
    const root = mount(host);

    // Act
    await act(async () => root.render(<TransferScreen />));

    // Assert
    expect(host.textContent).toContain("SQL inserts");
  });
});

describe("TransferScreen on Cassandra", () => {
  const profile = { id: "c", name: "c", engine: "cassandra" as const, host: "h", port: 9042, database: "d", user: "u", ssl: "off" as const, environment: "development" as const, readOnly: false };

  const show = async () => {
    useApp.setState({ connections: [profile], activeId: "c", connected: { c: true }, completion: { c: [{ schema: "d", table: "t", view: false, columns: [] }] } });
    const host = document.body.appendChild(document.createElement("div"));
    await act(async () => mount(host).render(<TransferScreen />));
    return host;
  };

  it("offers CQL inserts for a table", async () => {
    // Act
    const host = await show();

    // Assert
    expect(host.textContent).toContain("CQL inserts");
  });

  it("says the inserts are not a backup", async () => {
    // Arrange
    const host = await show();
    const format = [...host.querySelectorAll("select")].find((s) => s.querySelector('option[value="sql"]'))!;

    // Act
    await act(async () => {
      format.value = "sql";
      format.dispatchEvent(new Event("change", { bubbles: true }));
    });

    // Assert
    expect(host.textContent).toContain("This is not a backup");
  });
});
