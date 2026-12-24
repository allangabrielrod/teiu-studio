import { useEffect, useState } from "react";
import { shortDate } from "../../app/dates";
import { useApp } from "../../app/store";
import { api, toDbError, type Library, type SavedQuery } from "../../ipc";

/** Queries of a folder (all of them when `null`) whose name or SQL contains `text`. */
export function filterSaved(queries: SavedQuery[], text: string, folder: string | null) {
  const needle = text.trim().toLowerCase();
  return queries.filter(
    (q) =>
      (folder === null || q.folder === folder) &&
      (q.name.toLowerCase().includes(needle) || q.sql.toLowerCase().includes(needle)),
  );
}

/** "today", "yesterday", "this week" (the last seven days) or the date, as `t` says them. */
export function formatLastRun(lastRunAt: number | null, now: number, language: string, t: (key: string) => string) {
  if (lastRunAt === null) return t("never");
  const then = new Date(lastRunAt);
  const day = new Date(now);
  if (then.toDateString() === day.toDateString()) return t("today");
  day.setDate(day.getDate() - 1);
  if (then.toDateString() === day.toDateString()) return t("yesterday");
  day.setDate(day.getDate() - 5);
  day.setHours(0, 0, 0, 0);
  return then >= day ? t("this week") : shortDate(then, language, now);
}

/** The stored queries and folders; `undefined` until they are read. */
export function useSaved() {
  const version = useApp((s) => s.savedVersion);
  const [library, setLibrary] = useState<Library>();
  useEffect(() => {
    let current = true;
    api.listSaved().then(
      (read) => current && setLibrary(read),
      (error) => {
        if (!current) return;
        setLibrary({ queries: [], folders: [] });
        useApp.getState().notify(toDbError(error).message);
      },
    );
    return () => { current = false; };
  }, [version]);
  return library;
}
