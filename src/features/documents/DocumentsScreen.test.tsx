// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../../ipc";

const text = '{"_id": {"$oid": "65a0f1c2e4b0f1c2e4b0f1c2"}, "name": "Desk lamp"}';
const findDocuments = vi.fn(async () => ({ documents: [{ text, editable: true }], total: 1 }));
const deleteDocument = vi.fn(async () => {});
vi.mock("../../ipc", () => ({ api: { findDocuments, deleteDocument }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useDocuments } = await import("./store");
const { DocumentsScreen } = await import("./DocumentsScreen");

const profile: Profile = { id: "m", name: "catalog", engine: "mongodb", host: "localhost", port: 27017, database: "admin", user: "", ssl: "off", environment: "development", readOnly: false };

let root: Root;
const mount = async (change: Partial<Profile> = {}, view = false, writable = false) => {
  useApp.setState({ connections: [{ ...profile, ...change }], activeId: "m", connected: { m: true }, writable: { m: writable } });
  useDocuments.getState().select({ connectionId: "m", database: "catalog", name: "products", view });
  root = createRoot(document.body.appendChild(document.createElement("div")));
  await act(async () => root.render(<DocumentsScreen />));
};
const button = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === label)!;
const press = (label: string) => act(async () => button(label).click());

beforeEach(() => vi.clearAllMocks());
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

describe("documents screen", () => {
  it("shows an ObjectId as the shell writes it", async () => {
    // Act
    await mount();

    // Assert
    expect(document.body.textContent).toContain('ObjectId("65a0f1c2e4b0f1c2e4b0f1c2")');
  });

  it("offers no writing on a read-only connection", async () => {
    // Act
    await mount({ readOnly: true });

    // Assert
    expect([button("Add document").disabled, button("Edit").disabled]).toEqual([true, true]);
  });

  it("offers no writing on production before it is enabled", async () => {
    // Act
    await mount({ environment: "production" });

    // Assert
    expect([button("Add document").disabled, button("Edit").disabled]).toEqual([true, true]);
  });

  it("offers no writing on a view", async () => {
    // Act
    await mount({}, true);

    // Assert
    expect(button("Add document").disabled).toBe(true);
  });

  it("deletes nothing before the deletion is confirmed", async () => {
    // Arrange
    await mount();
    await press("Edit");

    // Act
    await press("Delete");

    // Assert
    expect(deleteDocument).not.toHaveBeenCalled();
  });

  it("deletes the document once confirmed", async () => {
    // Arrange
    await mount();
    await press("Edit");
    await press("Delete");

    // Act
    await press("Delete");

    // Assert
    expect(deleteDocument).toHaveBeenCalledWith("m", { database: "catalog", name: "products" }, text, true);
  });

  it("asks for the connection's name to delete on production", async () => {
    // Arrange
    await mount({ environment: "production" }, false, true);
    await press("Edit");

    // Act
    await press("Delete");

    // Assert
    expect(button("Delete").disabled).toBe(true);
  });
});
