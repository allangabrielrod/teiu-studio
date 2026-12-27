// @vitest-environment jsdom
/** The forms that keep what is typed to themselves have to tell the updater. */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../../ipc";

vi.mock("../../ipc", () => ({
  api: { collectionStructure: async () => ({ sampled: 1, fields: [], indexes: [] }) },
  toDbError: (e: unknown) => e,
}));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { hasLocalEdits } = await import("./unsaved");
const { ConnectionForm } = await import("../connections/ConnectionForm");
const { Structure } = await import("../documents/Structure");
const { NewKeyDialog } = await import("../keys/NewKeyDialog");
const { AddColumn } = await import("../table/AddColumn");
const { JsonPanel } = await import("../table/JsonPanel");
const { NewRoleDialog } = await import("../users/NewRoleDialog");
const { dialectFor } = await import("../users/dialect");

const profile: Profile = { id: "a", name: "shop", engine: "mongodb", host: "localhost", port: 1, database: "shop", user: "", ssl: "off", environment: "development", readOnly: false };
const none = () => {};
const forms: [string, ReactNode][] = [
  ["a connection", <ConnectionForm id={null} />],
  ["an index", <Structure profile={profile} collection={{ database: "shop", name: "orders" }} canWrite />],
  ["a key", <NewKeyDialog id="a" taken={[]} onCreated={none} onClose={none} />],
  ["a column", <AddColumn table={{ connectionId: "a", database: "shop", schema: "public", name: "orders" }} onClose={none} onAdded={none} />],
  ["a role", <NewRoleDialog target={{ connectionId: "a", database: "shop" }} data={{ roles: [], memberships: [], canCreate: true, logins: false }} dialect={dialectFor("postgres")} scope="users" onClose={none} />],
  ["a JSON value", <JsonPanel column={{ name: "data", dataType: "jsonb", nullable: true, generated: false }} where="" engine="postgres" value={"\"a\""} original={"\"a\""} onSave={none} onClose={none} />],
];

let host: HTMLElement;
let root: Root;

/** React follows the value through the native setter. */
const type = () =>
  act(async () => {
    const field = host.querySelector<HTMLInputElement | HTMLTextAreaElement>("input:not([type=checkbox]), textarea")!;
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")!.set!.call(field, "\"typed\"");
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });

beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe.each(forms)("the form of %s", (_, form) => {
  it("holds nothing when it opens", async () => {
    // Act
    await act(async () => root.render(form));

    // Assert
    expect(hasLocalEdits()).toBe(false);
  });

  it("holds unsaved work once typed in", async () => {
    // Arrange
    await act(async () => root.render(form));

    // Act
    await type();

    // Assert
    expect(hasLocalEdits()).toBe(true);
  });
});
