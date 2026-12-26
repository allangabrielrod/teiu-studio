import { useEffect } from "react";
import { usePreferences } from "../settings/preferences";
import { DAY, useUpdate } from "./store";

const HOUR = 60 * 60 * 1000;

/** A check at launch and then once a day. Looked at each hour, since a computer that
 * slept does not keep a day's timer. */
export function useUpdateSchedule(ready: boolean) {
  useEffect(() => {
    if (!ready) return;
    const check = () => {
      if (usePreferences.getState().values.autoUpdateCheck) void useUpdate.getState().check(false);
    };
    check();
    const timer = setInterval(() => {
      if (Date.now() - (useUpdate.getState().lastCheck ?? 0) >= DAY) check();
    }, HOUR);
    return () => clearInterval(timer);
  }, [ready]);
}
