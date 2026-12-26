// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../../ipc";

const text = '{"_id": {"$oid": "65a0f1c2e4b0f1c2e4b0f1c2"}, "name": "Desk lamp"}';
const findDocuments = vi.fn(async () => ({ documents: [{ text, editable: true }], total: 1 }));
const deleteDocument = vi.fn(async () => {});
const replaceDocument = vi.fn(async () => {});
const collectionStructure = vi.fn(async () => ({ sampled: 1, fields: [], indexes: [{ name: "name_1", keys: '{"name":1}', unique: false, options: "" }] }));
const dropIndex = vi.fn(async () => {});
const listHistory = vi.fn(async () => []);
vi.mock("../../ipc", () => ({ api: { findDocuments, deleteDocument, replaceDocument, collectionStructure, dropIndex, listHistory }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { useDocuments } = await import("./store");
const { useDocumentDraft } = await import("./edit");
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

beforeEach(() => {
  vi.clearAllMocks();
  useDocumentDraft.setState({ draft: null });
});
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

    // Act
    await press("Delete");

    // Assert
    expect(deleteDocument).not.toHaveBeenCalled();
  });

  it("deletes the document once confirmed", async () => {
    // Arrange
    await mount();
    await press("Delete");

    // Act
    await press("Delete document");

    // Assert
    expect(deleteDocument).toHaveBeenCalledWith("m", { database: "catalog", name: "products" }, text, true);
  });

  it("asks for the connection's name to delete on production", async () => {
    // Arrange
    await mount({ environment: "production" }, false, true);

    // Act
    await press("Delete");

    // Assert
    expect(button("Delete document").disabled).toBe(true);
  });

  it("waits for Find before running a find opened from the history", async () => {
    // Arrange
    useApp.setState({ connections: [profile], activeId: "m", connected: { m: true } });
    useDocuments.getState().select({ connectionId: "m", database: "catalog", name: "products", view: false, pending: true });
    root = createRoot(document.body.appendChild(document.createElement("div")));

    // Act
    await act(async () => root.render(<DocumentsScreen />));

    // Assert
    expect(findDocuments).not.toHaveBeenCalled();
  });

  it("sends the sort and the projection, and records the find", async () => {
    // Arrange
    useApp.setState({ connections: [profile], activeId: "m", connected: { m: true } });
    const query = { filter: "", sort: '{"name": 1}', projection: '{"name": 1}' };
    useDocuments.getState().select({ connectionId: "m", database: "catalog", name: "products", view: false, pending: true, query });
    root = createRoot(document.body.appendChild(document.createElement("div")));
    await act(async () => root.render(<DocumentsScreen />));

    // Act
    await press("Find");

    // Assert
    expect(findDocuments).toHaveBeenCalledWith("m", { database: "catalog", name: "products" }, query, 0, 50, expect.anything(), true);
  });

  it("drops no index before it is confirmed", async () => {
    // Arrange
    await mount();
    await press("Structure");

    // Act
    await press("Drop");

    // Assert
    expect(dropIndex).not.toHaveBeenCalled();
  });

  it("drops no index on a read-only connection", async () => {
    // Arrange
    await mount({ readOnly: true });

    // Act
    await press("Structure");

    // Assert
    expect(button("Drop").disabled).toBe(true);
  });

  const type = (label: string, value: string, at = 0) =>
    act(async () => {
      const input = document.querySelectorAll<HTMLInputElement>(`input[aria-label="${label}"]`)[at];
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });

  it("edits a document in its card, without a dialog", async () => {
    // Arrange
    await mount();

    // Act
    await press("Edit");

    // Assert
    expect([!!document.querySelector(".medit"), !!document.querySelector('[role="dialog"]')]).toEqual([true, false]);
  });

  it("saves the whole document with the value typed", async () => {
    // Arrange
    await mount();
    await press("Edit");
    await type("Value", "Floor lamp", 1);

    // Act
    await press("Save changes");

    // Assert
    expect(replaceDocument).toHaveBeenCalledWith("m", { database: "catalog", name: "products" }, text, '{\n  "_id": { "$oid": "65a0f1c2e4b0f1c2e4b0f1c2" },\n  "name": "Floor lamp"\n}');
  });

  it("keeps what was typed when the server refuses it", async () => {
    // Arrange
    replaceDocument.mockRejectedValueOnce({ kind: "other", message: "The document changed" });
    await mount();
    await press("Edit");
    await type("Value", "Floor lamp", 1);

    // Act
    await press("Save changes");

    // Assert
    expect(document.querySelectorAll<HTMLInputElement>('input[aria-label="Value"]')[1].value).toBe("Floor lamp");
  });

  it("asks before discarding what was typed", async () => {
    // Arrange
    await mount();
    await press("Edit");
    await type("Value", "Floor lamp", 1);

    // Act
    await press("Cancel");

    // Assert
    expect(document.body.textContent).toContain("Discard your changes?");
  });
});
