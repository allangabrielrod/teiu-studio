import { beforeEach, describe, expect, it, vi } from "vitest";

const connect = vi.fn();
const trustHostKey = vi.fn();
vi.mock("../ipc", () => ({
  api: { connect, trustHostKey, disconnect: vi.fn(async () => {}), completion: vi.fn(async () => []) },
  toDbError: (e: unknown) => ({ kind: "connection", message: String(e) }),
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { useApp } = await import("./store");

describe("useDatabase", () => {
  beforeEach(() => {
    connect.mockReset();
    useApp.setState({ activeId: "a", connected: { a: true }, writable: { a: true }, databases: {}, runs: {}, connecting: null });
  });

  it("opens a session on the picked database and drops write access", async () => {
    connect.mockResolvedValue(undefined);
    await useApp.getState().useDatabase("other");
    expect(connect).toHaveBeenCalledWith("a", "other");
    expect(useApp.getState()).toMatchObject({ databases: { a: "other" }, connected: { a: true }, writable: {} });
  });

  it("keeps the current database when the new one cannot be opened", async () => {
    connect.mockRejectedValue("denied");
    await useApp.getState().useDatabase("other");
    expect(useApp.getState()).toMatchObject({ databases: {}, connected: { a: true }, writable: { a: true }, connecting: null });
  });
});

describe("trustHostKey", () => {
  const hostKey = { host: "bastion", port: 22, fingerprint: "SHA256:abc", key: "k" };

  beforeEach(() => {
    connect.mockReset().mockResolvedValue(undefined);
    trustHostKey.mockReset();
    useApp.setState({ activeId: "a", connected: {}, databases: {}, runs: {}, connecting: null });
  });

  it("connects again once the key is recorded", async () => {
    // Arrange
    trustHostKey.mockResolvedValue(undefined);

    // Act
    await useApp.getState().trustHostKey("a", hostKey);

    // Assert
    expect(useApp.getState().connected).toEqual({ a: true });
  });

  it("does not connect when the key cannot be recorded", async () => {
    // Arrange
    trustHostKey.mockRejectedValue("changed");

    // Act
    await useApp.getState().trustHostKey("a", hostKey);

    // Assert
    expect(connect).not.toHaveBeenCalled();
  });
});
