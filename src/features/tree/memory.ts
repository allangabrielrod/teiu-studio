/** What the object browser remembers between runs: open nodes and picked databases. */
import { create } from "zustand";
import type { NodeRef } from "../../ipc";

const TREE_KEY = "teiu-tree";
const DATABASES_KEY = "teiu-databases";

function read<T>(key: string): Record<string, T> {
  try {
    return JSON.parse(localStorage.getItem(key) ?? "{}") ?? {};
  } catch {
    return {};
  }
}

export const readDatabases = () => read<string>(DATABASES_KEY);
export const writeDatabases = (databases: Record<string, string>) =>
  localStorage.setItem(DATABASES_KEY, JSON.stringify(databases));

/** Identifies a node whatever the language of its label. */
export const nodeKey = ({ kind, database, schema, name }: NodeRef) =>
  JSON.stringify([kind, database ?? null, schema ?? null, name ?? null]);

interface State {
  /** By connection, then node: whether it was left open. A node never touched is absent. */
  open: Record<string, Record<string, boolean>>;
  setOpen(connectionId: string, key: string, open: boolean): void;
  forget(connectionId: string): void;
}

export const useTreeMemory = create<State>()((set, get) => {
  const save = (open: State["open"]) => {
    localStorage.setItem(TREE_KEY, JSON.stringify(open));
    set({ open });
  };
  return {
    open: read<Record<string, boolean>>(TREE_KEY),
    setOpen(connectionId, key, open) {
      save({ ...get().open, [connectionId]: { ...get().open[connectionId], [key]: open } });
    },
    forget(connectionId) {
      const { [connectionId]: _, ...rest } = get().open;
      save(rest);
    },
  };
});
