/** What restarting the app now would interrupt or lose, as far as the interface knows: open
 * transactions are asked of the servers. The editor's tabs are kept. */
import { useApp } from "../../app/store";
import { useBackup } from "../backup/backup";
import { isDirty, useKeyDraft } from "../keys/edit";
import { useTables } from "../table/store";
import { isDirty as isDocumentDirty, useDocumentDraft } from "../documents/edit";
import { useExport } from "../transfer/export";
import { useImport } from "../transfer/import";
import { useKeyTransfer } from "../transfer/keys";
import { useUsers } from "../users/store";
import { hasLocalEdits } from "./unsaved";

export function workInProgress() {
  const { runs, plans } = useApp.getState();
  const draft = useKeyDraft.getState().draft;
  const document = useDocumentDraft.getState().draft;
  return {
    running:
      [...Object.values(runs), ...Object.values(plans)].some((r) => r.status === "running") ||
      !!useBackup.getState().running ||
      !!useImport.getState().running ||
      !!useKeyTransfer.getState().running ||
      useExport.getState().phase !== "idle",
    unsaved:
      Object.values(useTables.getState().tables).some((t) => Object.keys(t.changed).length > 0 || t.added.length > 0) ||
      Object.values(useUsers.getState().targets).some((u) => Object.keys(u.drafts).length > 0) ||
      (!!draft && isDirty(draft)) ||
      (!!document && isDocumentDirty(document)) ||
      hasLocalEdits(),
  };
}
