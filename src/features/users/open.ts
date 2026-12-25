import { useApp } from "../../app/store";
import { useUsers, type Scope } from "./store";

/** Opens the screen of a connection's users, on a role or on one of the two lists. */
export async function openUsers(connectionId: string, view: { selected?: string; scope?: Scope } = {}) {
  await useApp.getState().open(connectionId);
  const { activeId, connected, connections, databases, show } = useApp.getState();
  if (activeId !== connectionId || !connected[connectionId]) return;
  const database = databases[connectionId] ?? connections.find((c) => c.id === connectionId)!.database;
  useUsers.getState().show({ connectionId, database }, { selected: view.selected ?? null, scope: view.scope ?? null, tab: null, filter: "" });
  show({ name: "users" });
}
