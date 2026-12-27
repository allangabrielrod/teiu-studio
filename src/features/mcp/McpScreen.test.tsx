// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { McpAssistant, McpOverview, Profile } from "../../ipc";

const mcp = {
  state: vi.fn(),
  activity: vi.fn(),
  setEnabled: vi.fn(),
  setGrant: vi.fn(),
  preset: vi.fn(),
  createAssistant: vi.fn(),
  rotateToken: vi.fn(),
  deleteAssistant: vi.fn(),
  revokeAssistant: vi.fn(),
};
vi.mock("../../ipc", () => ({ mcp, api: {}, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useMcp } = await import("./mcp");
const { McpScreen } = await import("./McpScreen");

const connection: Profile = {
  id: "c", name: "shop", host: "localhost", port: 5432, database: "shop", user: "u",
  ssl: "off", environment: "development", readOnly: false,
};
const assistant: McpAssistant = { id: "a", name: "Claude", createdAt: 0, grants: {} };
const overview: McpOverview = {
  enabled: false,
  assistants: [assistant],
  tools: [
    { tool: "run_read", changesData: false, available: true, engines: ["postgres", "sqlserver"] },
    { tool: "run_write", changesData: true, available: true, engines: ["postgres", "sqlserver"] },
  ],
  readGuards: { postgres: "session", mysql: "session", sqlserver: "app", oracle: "depends", mongodb: "app", redis: "app", cassandra: "app" },
};
const token = "teiu_secret";

let root: Root;
let container: HTMLElement;

async function render(profile: Profile = connection, state: McpOverview = overview) {
  mcp.state.mockResolvedValue(state);
  useApp.setState({ connections: [profile], activeId: profile.id });
  container = document.body.appendChild(document.createElement("div"));
  root = createRoot(container);
  await act(async () => root.render(<McpScreen />));
}

const button = (name: string, within: ParentNode = container) =>
  [...within.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") ?? b.textContent) === name)!;
const group = (name: string) => container.querySelector(`[role="group"][aria-label="${name}"]`)!;
const click = (element: HTMLElement) => act(async () => element.click());

beforeEach(() => {
  for (const mock of Object.values(mcp)) mock.mockReset();
  mcp.activity.mockResolvedValue([]);
  mcp.preset.mockResolvedValue({ run_read: "off", run_write: "off" });
  mcp.setGrant.mockImplementation(async (_assistant, _connection, grant) => grant);
  useMcp.setState({ overview: null, activity: [] });
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

describe("AI access", () => {
  it("says no assistant can reach the databases while the server is off", async () => {
    // Act
    await render();

    // Assert
    expect(container.textContent).toContain("No assistant can reach your databases.");
  });

  it("turns the server on", async () => {
    // Arrange
    await render();

    // Act
    await click(button("MCP server"));

    // Assert
    expect(mcp.setEnabled).toHaveBeenCalledWith(true);
  });

  it("allows a denied database from its banner", async () => {
    // Arrange
    await render();

    // Act
    await click(button("Turn on"));

    // Assert
    expect(mcp.setGrant).toHaveBeenCalledWith("a", "c", expect.objectContaining({ allowed: true }));
  });

  it("saves the level picked for a tool", async () => {
    // Arrange
    await render();

    // Act
    await click(button("Allow", group("Run read query")));

    // Assert
    expect(mcp.setGrant).toHaveBeenCalledWith("a", "c", expect.objectContaining({ tools: { run_read: "allow" } }));
  });

  const onProduction = { ...connection, environment: "production" as const };
  const pickAllow = () => click(button("Allow", group("Run write query")));

  it("saves nothing on production before the name is typed", async () => {
    // Arrange
    await render(onProduction);

    // Act
    await pickAllow();

    // Assert
    expect(mcp.setGrant).not.toHaveBeenCalled();
  });

  it("lets an assistant write to production once the name is typed", async () => {
    // Arrange
    await render(onProduction);
    await pickAllow();
    const input = document.querySelector<HTMLInputElement>("form input[value='']")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "shop");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });

    // Act
    await click(button("Allow", input.closest("form")!));

    // Assert
    expect(mcp.setGrant).toHaveBeenCalledWith("a", "c", expect.objectContaining({ productionWrites: true, tools: { run_write: "allow" } }));
  });

  it("advises a user that cannot write where only the app guards reads", async () => {
    // Act
    await render({ ...connection, engine: "sqlserver" });

    // Assert
    expect(container.textContent).toContain("Use a database user that cannot write.");
  });

  it("shows no read-only advice where the database session enforces it", async () => {
    // Act
    await render();

    // Assert
    expect(container.textContent).not.toContain("Use a database user that cannot write.");
    expect(container.textContent).not.toContain("Oracle has read-only sessions");
  });

  it("says what hidden columns do not cover", async () => {
    // Arrange
    await render();

    // Act
    await click(button("Limits"));

    // Assert
    expect(container.textContent).toContain("Not covered: views and functions");
  });

  it.each(["Rows per result", "Query timeout"])("saves no limit when %s is unlimited", async (rule) => {
    // Arrange
    await render();
    await click(button("Limits"));

    // Act
    await click(button("Unlimited", group(rule)));

    // Assert
    const key = rule === "Rows per result" ? "rows" : "timeoutSeconds";
    expect(mcp.setGrant.mock.lastCall![2].limits[key]).toBeNull();
  });

  it("shows the configuration of a new token once confirmed", async () => {
    // Arrange
    mcp.rotateToken.mockResolvedValue({ assistant, config: token });
    await render();
    await click(button("Copy config"));

    // Act
    await click(button("Make a new token"));

    // Assert
    expect(container.querySelector("pre")!.textContent).toBe(token);
  });

  it("drops the token when its dialog closes", async () => {
    // Arrange
    mcp.rotateToken.mockResolvedValue({ assistant, config: token });
    await render();
    await click(button("Copy config"));
    await click(button("Make a new token"));

    // Act
    await click(button("Done"));

    // Assert
    expect(container.textContent).not.toContain(token);
  });

  it("asks for a name before the first assistant has a configuration", async () => {
    // Arrange
    await render(connection, { ...overview, assistants: [] });

    // Act
    await click(button("Copy config"));

    // Assert
    expect(container.querySelector('[aria-label="Add assistant"] input')).not.toBeNull();
  });

  it("takes every database from an assistant", async () => {
    // Arrange
    await render();

    // Act
    await click(button("Revoke on all databases"));

    // Assert
    expect(mcp.revokeAssistant).toHaveBeenCalledWith("a");
  });

  it("lists what assistants asked", async () => {
    // Arrange
    mcp.activity.mockResolvedValue([{ at: 0, assistant: "Claude", connection: "shop", tool: "run_read", request: "SELECT 1", outcome: "refused", detail: null, rows: null }]);

    // Act
    await render();

    // Assert
    expect(container.querySelector("tbody")!.textContent).toContain("run_read · SELECT 1");
  });
});
