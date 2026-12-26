import { useApp } from "../../app/store";
import type { Engine, TreeNode } from "../../ipc";
import { SERVER } from "./dialect";
import { useUsers, type Scope } from "./store";

/** Opens the screen of a connection's users, on a role or on one of the two lists. */
export async function openUsers(connectionId: string, view: { selected?: string; scope?: Scope; database?: string } = {}) {
  await useApp.getState().open(connectionId);
  if (view.database && !(await useApp.getState().openOn(connectionId, view.database))) return;
  const { activeId, connected, connections, databases, show } = useApp.getState();
  if (activeId !== connectionId || !connected[connectionId]) return;
  const database = databases[connectionId] ?? connections.find((c) => c.id === connectionId)!.database;
  useUsers.getState().show({ connectionId, database }, { selected: view.selected ?? null, scope: view.scope ?? null, tab: null, filter: "" });
  show({ name: "users" });
}

/** What the screen opens on from a folder of users in the tree, or from one of them. */
export function usersView(engine: Engine, item: TreeNode): { selected?: string; scope?: Scope; database?: string } {
  // SQL Server's logins belong to no database.
  const login = engine === "sqlserver" && !item.node.database;
  if (item.dir) return login ? { scope: "logins" } : { database: item.node.database ?? undefined };
  if (login) return { selected: SERVER + item.label, scope: "logins" };
  // MySQL lists accounts as `'user'@'host'`.
  const selected = engine === "mysql" ? item.label.replace(/^'(.*)'@'(.*)'$/, "$1@$2") : item.label;
  return { selected, database: engine === "sqlserver" ? item.node.database ?? undefined : undefined };
}
