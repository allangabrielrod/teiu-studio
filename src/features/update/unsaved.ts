/** Edits that live only in a component, which a restart would lose. */
import { useEffect, useId } from "react";

const open = new Set<string>();

export const hasLocalEdits = () => open.size > 0;

/** Tells the updater that this component holds unsaved work while `dirty`. */
export function useUnsaved(dirty: boolean) {
  const id = useId();
  useEffect(() => {
    if (!dirty) return;
    open.add(id);
    return () => void open.delete(id);
  }, [id, dirty]);
}
