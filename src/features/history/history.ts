import { useEffect, useState } from "react";
import { useApp } from "../../app/store";
import { api, toDbError, type HistoryEntry } from "../../ipc";

/** Entries whose query contains `text`, on one connection when `connectionId` is given. */
export function filterHistory(entries: HistoryEntry[], text: string, connectionId: string) {
  const needle = text.trim().toLowerCase();
  return entries.filter(
    (e) => (!connectionId || e.connectionId === connectionId) && e.sql.toLowerCase().includes(needle),
  );
}

/** The time for today, "yesterday" as `yesterday` says it, and the date before that. */
export function formatWhen(startedAt: number, now: number, language: string, yesterday: string) {
  const then = new Date(startedAt);
  const day = new Date(now);
  if (then.toDateString() === day.toDateString()) {
    return then.toLocaleTimeString(language, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
  }
  day.setDate(day.getDate() - 1);
  return then.toDateString() === day.toDateString() ? yesterday : then.toLocaleDateString(language);
}

/** The stored history, newest first; `undefined` until it is read. */
export function useHistory() {
  const version = useApp((s) => s.historyVersion);
  const [entries, setEntries] = useState<HistoryEntry[]>();
  useEffect(() => {
    let current = true;
    api.listHistory().then(
      (list) => current && setEntries(list),
      (error) => {
        if (!current) return;
        setEntries([]);
        useApp.getState().notify(toDbError(error).message);
      },
    );
    return () => { current = false; };
  }, [version]);
  return entries;
}
