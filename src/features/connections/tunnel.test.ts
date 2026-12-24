import { describe, expect, it } from "vitest";
import { sshDraft, tunnelSettings, typedSecret } from "./tunnel";

const draft = { host: " bastion ", port: "2222", user: "deploy", method: "key" as const, keyFile: "~/.ssh/id" };

describe("tunnelSettings", () => {
  it("saves no tunnel when the option is off", () => {
    // Act
    const settings = tunnelSettings(false, draft);

    // Assert
    expect(settings).toBeNull();
  });

  it("turns the typed fields into tunnel settings", () => {
    // Act
    const settings = tunnelSettings(true, draft);

    // Assert
    expect(settings).toEqual({ host: "bastion", port: 2222, user: "deploy", method: "key", keyFile: "~/.ssh/id" });
  });

  it("saves no key file when signing in with the agent", () => {
    // Act
    const settings = tunnelSettings(true, { ...draft, method: "agent" });

    // Assert
    expect(settings?.keyFile).toBe("");
  });
});

describe("sshDraft", () => {
  it("starts a new tunnel on port 22", () => {
    // Act
    const fields = sshDraft(null);

    // Assert
    expect(fields.port).toBe("22");
  });
});

describe("typedSecret", () => {
  it("keeps the stored secret when the field of a saved connection is blank", () => {
    // Act
    const secret = typedSecret("a", "");

    // Assert
    expect(secret).toBeNull();
  });

  it("sends a blank secret for a new connection", () => {
    // Act
    const secret = typedSecret(null, "");

    // Assert
    expect(secret).toBe("");
  });
});
