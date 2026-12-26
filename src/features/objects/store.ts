/** The object tabs of the SQL workspace, beside the query tabs. */
import { create } from "zustand";
import type { NodeRef } from "../../ipc";

export type ObjectKind = "table" | "view" | "matview" | "function" | "sequence" | "type";
export type ObjectView = "data" | "columns" | "indexes" | "definition";

export interface DbObject {
  connectionId: string;
  database: string;
  schema: string;
  kind: ObjectKind;
  /** As the tree shows it: a function has its argument types. */
  name: string;
}

export interface ObjectTab extends DbObject {
  id: string;
  view: ObjectView;
}

const kinds: Record<ObjectKind, { label: string; views: ObjectView[] }> = {
  table: { label: "Table", views: ["data", "columns", "indexes", "definition"] },
  view: { label: "View", views: ["data", "definition"] },
  matview: { label: "Materialized view", views: ["data", "definition"] },
  function: { label: "Function", views: ["definition"] },
  sequence: { label: "Sequence", views: ["definition"] },
  type: { label: "Type", views: ["definition"] },
};

export const kindOf = (kind: ObjectKind) => kinds[kind];

export const isObjectKind = (kind: string): kind is ObjectKind => kind in kinds;

export const objectId = ({ connectionId, database, schema, kind, name }: DbObject) =>
  JSON.stringify([connectionId, database, schema, kind, name]);

export const nodeOf = ({ database, schema, kind, name }: DbObject): NodeRef => ({ database, schema, kind, name });

interface State {
  tabs: ObjectTab[];
  /** The object tab shown in place of the editor, if one is. */
  activeId: string | null;
  /** A drop waiting to be confirmed. */
  dropping: { object: DbObject; statement: string } | null;
  /** Shows the object's tab, adding it if needed. */
  open(object: DbObject, view?: ObjectView): void;
  setView(id: string, view: ObjectView): void;
  close(id: string): void;
  /** Goes back to the query tabs. */
  deselect(): void;
  forget(connectionId: string): void;
}

export const useObjects = create<State>()((set) => ({
  tabs: [],
  activeId: null,
  dropping: null,
  open: (object, view) =>
    set((s) => {
      const id = objectId(object);
      const known = s.tabs.some((t) => t.id === id);
      const tabs = known
        ? s.tabs.map((t) => (t.id === id && view ? { ...t, view } : t))
        : [...s.tabs, { ...object, id, view: view ?? kinds[object.kind].views[0] }];
      return { tabs, activeId: id };
    }),
  setView: (id, view) => set((s) => ({ tabs: s.tabs.map((t) => (t.id === id ? { ...t, view } : t)) })),
  close: (id) =>
    set((s) => {
      const index = s.tabs.findIndex((t) => t.id === id);
      const tabs = s.tabs.filter((t) => t.id !== id);
      // The neighbour takes its place; with none left, the query tabs do.
      const next = tabs[Math.max(0, index - 1)]?.id ?? null;
      return { tabs, activeId: s.activeId === id ? next : s.activeId };
    }),
  deselect: () => set({ activeId: null }),
  forget: (connectionId) =>
    set((s) => {
      const tabs = s.tabs.filter((t) => t.connectionId !== connectionId);
      return { tabs, activeId: tabs.some((t) => t.id === s.activeId) ? s.activeId : null, dropping: null };
    }),
}));
