// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { NodeRef, Profile } from "../../ipc";

const api = vi.hoisted(() => ({
  connect: vi.fn(async () => {}),
  completion: vi.fn(async () => []),
  treeChildren: vi.fn(async (_: string, node: NodeRef) =>
    node.kind === "server"
      ? [{ label: "Databases", icon: "database", dir: true, expandable: true, node: { kind: "databases" } }]
      : [{ label: "shop_dev", icon: "database", dir: false, expandable: true, node: { kind: "database", database: "shop_dev" } }],
  ),
}));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => ({ kind: "sql", message: String(e) }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useTreeMemory } = await import("./memory");
const { ObjectTree } = await import("./ObjectTree");

const profile = (id: string): Profile => ({
  id, name: id, host: "h", port: 1, database: "d", user: "u", ssl: "off", environment: "development", readOnly: false,
});

let root: Root;
let host: HTMLElement;

const render = async () => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  await act(async () => root.render(<ObjectTree />));
};
/** The open or close button of a node. */
const twisty = (label: string) => host.querySelector<HTMLButtonElement>(`.tw[aria-label="${label}"]`)!;
const click = (label: string) => act(async () => twisty(label).click());

describe("ObjectTree", () => {
  beforeEach(() => {
    useTreeMemory.setState({ open: {} });
    useApp.setState({
      connections: [profile("a"), profile("b")],
      activeId: "a",
      connected: { a: true, b: true },
      treeVersion: {},
    });
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("opens the current connection by default", async () => {
    // Act
    await render();

    // Assert
    expect(twisty("a").getAttribute("aria-expanded")).toBe("true");
  });

  it("keeps another connection closed by default", async () => {
    // Act
    await render();

    // Assert
    expect(twisty("b").getAttribute("aria-expanded")).toBe("false");
  });

  it("keeps a closed current connection closed", async () => {
    // Arrange
    await render();
    await click("a");
    await act(async () => root.unmount());

    // Act
    await render();

    // Assert
    expect(twisty("a").getAttribute("aria-expanded")).toBe("false");
  });

  it("opens a connection it connects, even if it was left closed", async () => {
    // Arrange
    useApp.setState({ connected: {} });
    useTreeMemory.setState({ open: { a: { '["server",null,null,null]': false } } });
    await render();

    // Act
    await click("a");

    // Assert
    expect(twisty("a").getAttribute("aria-expanded")).toBe("true");
  });

  it("keeps opened nodes open after a refresh", async () => {
    // Arrange
    await render();
    await click("Databases");

    // Act
    await act(async () => useApp.getState().refresh("a"));

    // Assert
    expect(twisty("Databases").getAttribute("aria-expanded")).toBe("true");
  });
});
