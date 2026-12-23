/**
 * Closes connections left unused for longer than the preference. A connection is in use
 * while the user works in the window with it active, and while something of it is running or
 * waiting to be saved. Rust has the last word: it keeps a session with an open transaction.
 */
import { useEffect } from "react";
import { useBackup } from "../features/backup/backup";
import { usePreferences } from "../features/settings/preferences";
import { useTables } from "../features/table/store";
import { useApp } from "./store";

const CHECK_EVERY_MS = 30_000;

/** When each connected connection was last in use. */
const lastUsed = new Map<string, number>();

/** Whether work of the connection is running or waiting on the user. */
function busy(id: string) {
  const { runs, plans } = useApp.getState();
  const running = [...Object.values(runs), ...Object.values(plans)].some(
    (r) => r.connectionId === id && (r.status === "running" || r.status === "confirm"),
  );
  if (useBackup.getState().runningOn === id) return true;
  return running || Object.entries(useTables.getState().tables).some(
    ([key, table]) =>
      JSON.parse(key)[0] === id &&
      (Object.keys(table.changed).length > 0 || table.added.length > 0 || !!table.review || table.applying || table.loading),
  );
}

export function touch(id: string, now = Date.now()) {
  lastUsed.set(id, now);
}

export function checkIdle(now = Date.now()) {
  const minutes = usePreferences.getState().values.idleDisconnect;
  const { connected, disconnectIdle } = useApp.getState();
  for (const id of lastUsed.keys()) if (!connected[id]) lastUsed.delete(id);
  for (const id of Object.keys(connected)) {
    const used = lastUsed.get(id);
    if (used === undefined || busy(id)) touch(id, now);
    else if (minutes !== null && now - used >= minutes * 60_000) {
      // If it is refused, a whole period passes before asking again.
      touch(id, now);
      void disconnectIdle(id);
    }
  }
}

export function useIdleDisconnect() {
  useEffect(() => {
    const onInput = () => {
      const { activeId } = useApp.getState();
      if (activeId) touch(activeId);
    };
    const inputs = ["pointerdown", "keydown", "wheel"];
    inputs.forEach((type) => window.addEventListener(type, onInput, true));
    const timer = setInterval(() => checkIdle(), CHECK_EVERY_MS);
    return () => {
      inputs.forEach((type) => window.removeEventListener(type, onInput, true));
      clearInterval(timer);
    };
  }, []);
}
