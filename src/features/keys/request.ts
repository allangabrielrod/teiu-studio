import { create } from "zustand";
import { useApp } from "../../app/store";

/** What the object tree asks the keys screen to show. */
export interface KeysRequest {
  connectionId: string;
  database: string;
  key?: string;
  prefix?: string;
}

export const useKeysRequest = create<{ request: KeysRequest | null }>(() => ({ request: null }));

/** A `MATCH` pattern for the keys that start with `prefix`, read literally. */
export const startingWith = (prefix: string) =>
  // The prefix arrives with its backslashes doubled, as keys do; a pattern escapes them the same way.
  `${prefix.replace(/[*?[\]]/g, "\\$&")}*`;

/** Shows keys of a database, switching to it first. */
export async function openKeys(connectionId: string, database: string, what: { key?: string; prefix?: string }) {
  if (!(await useApp.getState().openOn(connectionId, database))) return;
  useKeysRequest.setState({ request: { connectionId, database, ...what } });
  useApp.getState().showKeyConsole(false);
  useApp.getState().show({ name: "workspace" });
}
