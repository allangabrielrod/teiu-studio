/**
 * When scheduled backups are due, in local time. They run only while the app is open; one
 * missed while it was closed runs once, when it is next open.
 */
import { useEffect } from "react";
import type { BackupSchedule } from "../../ipc";
import { useBackup } from "./backup";

const HOUR = 2;
const CHECK_EVERY_MS = 60_000;

const at = (time: number, daysLater: number) => {
  const day = new Date(time);
  return new Date(day.getFullYear(), day.getMonth(), day.getDate() + daysLater, HOUR).getTime();
};

/** The first 02:00 after it was turned on, then one day or one week after the last run. */
export function nextRun({ repeat, since, lastRun }: BackupSchedule) {
  if (lastRun !== null) return at(lastRun, repeat === "daily" ? 1 : 7);
  return at(since, at(since, 0) > since ? 0 : 1);
}

/** Checks once the connections and language are `ready`, then every minute. */
export function useScheduledBackups(ready: boolean) {
  useEffect(() => {
    if (!ready) return;
    const check = () => void useBackup.getState().runDue();
    check();
    const timer = setInterval(check, CHECK_EVERY_MS);
    return () => clearInterval(timer);
  }, [ready]);
}
