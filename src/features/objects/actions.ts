/** What the tree, its menu and the object tabs do with an object. */
import { useApp } from "../../app/store";
import { api } from "../../ipc";
import { useBackup } from "../backup/backup";
import { useObjects, objectId, nodeOf, type DbObject, type ObjectView } from "./store";

const quote = (name: string) => `"${name.replace(/"/g, '""')}"`;

/** A query on the object, to start from. It is not run. */
export function queryFor({ schema, kind, name }: DbObject) {
  if (kind === "function") {
    const paren = name.indexOf("(");
    // The argument types stay as a comment, for the values to be written over.
    const args = name.slice(paren + 1, -1).replace(/\*\//g, "");
    return `SELECT * FROM ${quote(schema)}.${quote(name.slice(0, paren))}(${args && `/* ${args} */`});`;
  }
  const qualified = `${quote(schema)}.${quote(name)}`;
  if (kind === "type") return `SELECT NULL::${qualified};`;
  return `SELECT * FROM ${qualified} LIMIT 100;`;
}

/** Connects, switching to the object's database, and shows its tab. */
export async function openObject(object: DbObject, view?: ObjectView) {
  const app = useApp.getState();
  if (await app.openOn(object.connectionId, object.database)) useObjects.getState().open(object, view);
}

export async function newQueryFor(object: DbObject) {
  if (!(await useApp.getState().openOn(object.connectionId, object.database))) return;
  useApp.getState().copyToEditor(queryFor(object));
}

/** Shows the SQL dump of the backup screen with only that table selected. */
export async function exportDumpOf({ connectionId, database, schema, name }: DbObject) {
  if (!(await useApp.getState().openOn(connectionId, database))) return;
  useBackup.getState().dumpTable({ connectionId, database, schema, name });
  useApp.getState().show({ name: "backup" });
}

export async function copyName({ name }: DbObject) {
  try {
    await navigator.clipboard.writeText(name);
    useApp.getState().notify("Name copied");
  } catch (error) {
    useApp.getState().notifyError(error);
  }
}

/** Asks the server for the `DROP` statement and shows it to be confirmed. */
export async function askDrop(object: DbObject) {
  if (!(await useApp.getState().openOn(object.connectionId, object.database))) return;
  try {
    const outcome = await api.dropObject(object.connectionId, nodeOf(object), null);
    if (outcome.status === "needsConfirmation") {
      useObjects.setState({ dropping: { object, statement: outcome.statement } });
    }
  } catch (error) {
    useApp.getState().notifyError(error);
  }
}

export async function confirmDrop() {
  const { dropping } = useObjects.getState();
  if (!dropping) return;
  const { object, statement } = dropping;
  useObjects.setState({ dropping: null });
  try {
    const outcome = await api.dropObject(object.connectionId, nodeOf(object), statement);
    // The object changed since it was shown: the new statement is confirmed instead.
    if (outcome.status === "needsConfirmation") {
      useObjects.setState({ dropping: { object, statement: outcome.statement } });
      return;
    }
    useObjects.getState().close(objectId(object));
    useApp.getState().refresh(object.connectionId);
    useApp.getState().notify("{0} was dropped", object.name);
  } catch (error) {
    useApp.getState().notifyError(error);
  }
  useApp.getState().historyChanged();
}
