import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { ServerInfo } from "../ipc";
import { missingFeature, serverWarning } from "./server";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("navigator", { userAgent: "Mac" });
vi.mock("./screens", () => ({ screens: { plan: { title: "Query planner", component: () => null } } }));

const { Rail } = await import("./Chrome");
const { useApp } = await import("./store");

const t = (key: string, ...args: (string | number)[]) => key.replace(/\{(\d+)\}/g, (_, i) => String(args[Number(i)]));

const old: ServerInfo = { name: "MySQL 8.0.40", oldest: "MySQL 8.4", support: "older", missing: [{ feature: "plan", needs: "MySQL 8.3" }] };

describe("missingFeature", () => {
  it("says which version a missing feature needs", () => {
    // Act
    const reason = missingFeature(t, old, "plan");

    // Assert
    expect(reason).toBe("MySQL 8.3 or later is needed. This server is MySQL 8.0.40.");
  });

  it("says that a feature no version has is not supported", () => {
    // Arrange
    const mariadb: ServerInfo = { name: "MariaDB 11.8.2", oldest: "MySQL 8.4", support: "other", missing: [{ feature: "plan", needs: null }] };

    // Act
    const reason = missingFeature(t, mariadb, "plan");

    // Assert
    expect(reason).toBe("Not available for MariaDB 11.8.2: it is not supported");
  });

  it("says nothing of a feature the server has", () => {
    // Act
    const reason = missingFeature(t, old, "backup");

    // Assert
    expect(reason).toBeUndefined();
  });
});

describe("serverWarning", () => {
  it("warns of a server older than the oldest supported one", () => {
    // Act
    const warning = serverWarning(old);

    // Assert
    expect(warning).toEqual(["{0} is older than {1}, the oldest supported version", "MySQL 8.0.40", "MySQL 8.4"]);
  });

  it("does not warn of a supported server", () => {
    // Act
    const warning = serverWarning({ ...old, support: "supported" });

    // Assert
    expect(warning).toBeUndefined();
  });
});

describe("Rail", () => {
  it("disables a tool the server is too old for", () => {
    // Arrange
    const connection = { id: "m", name: "shop", engine: "mysql" as const, host: "h", port: 3306, database: "shop", user: "u", ssl: "off" as const, environment: "development" as const, readOnly: false };
    // Rendering to text reads the store's initial state.
    Object.assign(useApp.getInitialState(), { connections: [connection], activeId: "m", servers: { m: old } });

    // Act
    const html = renderToStaticMarkup(createElement(Rail));

    // Assert
    expect(html).toMatch(/<button[^>]*aria-label="Query planner"[^>]*disabled/);
  });
});
