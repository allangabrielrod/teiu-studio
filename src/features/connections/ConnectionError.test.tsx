import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { DbError } from "../../ipc";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { ConnectionError } = await import("./ConnectionError");

const render = (error: Partial<DbError>) =>
  renderToStaticMarkup(
    createElement(ConnectionError, {
      title: "Could not connect.",
      error: { kind: "ssh", message: "m", detail: null, hint: null, line: null, ...error },
      tunneled: true,
      onTrust: () => {},
    }),
  );

describe("ConnectionError", () => {
  it("says that SSH failed", () => {
    // Act
    const html = render({ kind: "ssh" });

    // Assert
    expect(html).toContain("The SSH tunnel failed.");
  });

  it("says that the database failed behind the tunnel", () => {
    // Act
    const html = render({ kind: "connection" });

    // Assert
    expect(html).toContain("The database connection failed");
  });

  it("shows the fingerprint of an unknown host key before trusting it", () => {
    // Act
    const html = render({ hostKey: { host: "bastion", port: 22, fingerprint: "SHA256:abc", key: "k" } });

    // Assert
    expect(html).toContain("SHA256:abc");
  });

  it("offers no trust button without an unknown host key", () => {
    // Act
    const html = render({ message: "changed" });

    // Assert
    expect(html).not.toContain("Trust this host key");
  });

  it("shows the hint of a failed connection", () => {
    // Act
    const html = render({ kind: "connection", hint: "Check the password." });

    // Assert
    expect(html).toContain("Check the password.");
  });
});
