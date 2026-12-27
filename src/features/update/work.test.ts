import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../ipc", () => ({ api: {}, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { fieldsOf, typed, useDocumentDraft } = await import("../documents/edit");
const { useKeyTransfer } = await import("../transfer/keys");
const { workInProgress } = await import("./work");

const original = '{ "_id": 1, "name": "Ana" }';
const opened = { owner: "c", original, fields: fieldsOf(original), tab: "json" as const, text: original, bad: null };

beforeEach(() => {
  useDocumentDraft.setState({ draft: null });
  useKeyTransfer.setState({ running: null });
});

describe("what a restart would interrupt or lose", () => {
  it("is nothing when nothing is under way", () => {
    // Act
    const work = workInProgress();

    // Assert
    expect(work).toEqual({ running: false, unsaved: false });
  });

  it.each(["import", "export"] as const)("includes an %s of Redis keys", (running) => {
    // Arrange
    useKeyTransfer.setState({ running });

    // Act
    const work = workInProgress();

    // Assert
    expect(work.running).toBe(true);
  });

  it("includes a changed document whose editor is not on screen", () => {
    // Arrange
    useDocumentDraft.setState({ draft: typed(opened, '{ "_id": 1, "name": "Bia" }') });

    // Act
    const work = workInProgress();

    // Assert
    expect(work.unsaved).toBe(true);
  });

  it("includes a document whose text cannot be read", () => {
    // Arrange
    useDocumentDraft.setState({ draft: typed(opened, '{ "_id": 1, ') });

    // Act
    const work = workInProgress();

    // Assert
    expect(work.unsaved).toBe(true);
  });

  it("leaves out a document that was only opened", () => {
    // Arrange
    useDocumentDraft.setState({ draft: opened });

    // Act
    const work = workInProgress();

    // Assert
    expect(work.unsaved).toBe(false);
  });
});
