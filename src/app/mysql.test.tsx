// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../ipc";

vi.mock("../ipc", () => ({ api: { onFileDrop: () => () => {} }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("./store");
const { Rail } = await import("./Chrome");
const { TransferScreen } = await import("../features/transfer/TransferScreen");

const mysql: Profile = { id: "m", name: "shop", engine: "mysql", host: "localhost", port: 3306, database: "shop", user: "u", ssl: "prefer", environment: "development", readOnly: false };

let host: HTMLElement;
let root: Root;
const render = (node: ReactNode) => act(async () => root.render(node));

beforeEach(() => {
  useApp.setState({ connections: [mysql], activeId: mysql.id, connected: { m: true } });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("on a MySQL connection", () => {
  it("disables the query planner", async () => {
    // Act
    await render(<Rail />);

    // Assert
    expect(host.querySelector<HTMLButtonElement>('[aria-label="Query planner"]')!.disabled).toBe(true);
  });

  it("offers SQL inserts to export", async () => {
    // Act
    await render(<TransferScreen />);

    // Assert
    expect(host.querySelector('option[value="sql"]')).not.toBeNull();
  });

  it("says that import does not work", async () => {
    // Act
    await render(<TransferScreen />);

    // Assert
    expect(host.textContent).toContain("Import does not work with MySQL yet.");
  });
});
